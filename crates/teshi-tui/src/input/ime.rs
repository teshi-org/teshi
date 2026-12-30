//! Keep Vim commands on the keyboard layout and remember Fcitx5 for text entry.

use std::io::{self, IsTerminal, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crossterm::event::{DisableFocusChange, EnableFocusChange, Event};
use crossterm::execute;

use crate::app::{App, MainTab, MindMapFocus, ModelPanelMode};
use crate::authoring_tab::{RequirementsEditorMode, RequirementsFocus};

/// Modal input takes precedence over the editor underneath. In particular,
/// Visual selections and the `:` command prompt still need Latin shortcuts.
fn text_focused(app: &App) -> bool {
    if let Some(view) = &app.run_inspector {
        return view.searching;
    }
    if app.pending_delete.is_some()
        || app.quit_pending_confirm
        || app.ai_interrupt_confirm
        || app.has_external_change_prompt()
        || app.has_agent_change_prompt()
        || app.has_acp_permission_prompt()
        || app.has_unsaved_requirement_prompt()
        || app.screenshot.visible
        || app.action_overflow_menu.is_some()
        || app.settings_panel_active
        || app.agent().acp_controls_ui.picker_active()
    {
        return false;
    }
    if app.prompt_owns_input() {
        return app.command_palette.active
            || (app.help_guide.active && app.help_guide.search_active)
            || (app.agent_profile_panel_active && app.agent_panel_search_active)
            || (app.model_panel_active && app.model_panel_mode != ModelPanelMode::List)
            || (app.authoring_ui.requirement_picker_open && app.authoring_ui.search_active)
            || app.authoring_ui.overlay_accepts_text()
            || app.workspace_panel.is_form()
            || app.dir_picker.is_form()
            || app.project_switch.path_input().is_some();
    }

    let chat = || {
        app.ai_input_focused
            || app.chat_search_active
            || app.history_search.is_some()
            || app.composer_editor.is_some()
    };
    match app.active_tab {
        MainTab::Requirements => {
            app.authoring_ui.search_active
                || app.authoring_ui.doc_search_active
                || app.is_requirements_linked_inline_edit_active()
                || (app.authoring_ui.focus == RequirementsFocus::Editor
                    && app.authoring_ui.editor_mode == RequirementsEditorMode::Insert)
        }
        MainTab::TestPoints => app.test_points_ui.editing || app.test_points_ui.fe_search_active,
        MainTab::Explore => {
            app.step_input_active || (!app.explore_edit_mode && app.feature_browser.searching)
        }
        MainTab::MindMap => {
            app.step_input_active
                || (app.mindmap_focus == MindMapFocus::Main && app.mindmap_search_active)
                || (app.mindmap_focus == MindMapFocus::AiPanel && chat())
        }
        MainTab::Ai => {
            chat()
                || app.agent_title_rename.is_some()
                || (app.ai_sidebar_focused && app.ai_sidebar_searching)
        }
    }
}

// An SSH login can share the server's desktop bus with an unrelated window.
// Only an explicitly paired client may handle mode changes in this case.
enum Backend {
    Local { initial: bool },
    Ssh { token: String },
}

fn bridge_token(value: String) -> Option<String> {
    (value.len() == 32 && value.bytes().all(|b| b.is_ascii_hexdigit())).then_some(value)
}

// The client consumes these private OSC markers before they reach its terminal.
// No typed text, command, or input method name crosses this interface.
fn emit(token: &str, mode: char) {
    let mut out = io::stdout().lock();
    let _ = write!(out, "\x1b]teshi-ime;{token};{mode}\x07").and_then(|_| out.flush());
}

/// Use explicit activate/deactivate commands, never a synthetic Shift or
/// toggle. Bound the wait so an unresponsive desktop cannot hang the TUI.
fn remote(args: &[&str]) -> Option<Vec<u8>> {
    let mut child = Command::new("fcitx5-remote")
        .arg("--check")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return Some(child.wait_with_output().ok()?.stdout);
            }
            Ok(Some(_)) => return None,
            Ok(None) if start.elapsed() < Duration::from_millis(200) => {
                std::thread::sleep(Duration::from_millis(1));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn active() -> Option<bool> {
    match std::str::from_utf8(&remote(&[])?).ok()?.trim() {
        "1" => Some(false),
        "2" => Some(true),
        // State 0 means there is no usable input context.
        _ => None,
    }
}

fn set_active(value: bool) -> Option<()> {
    remote(&[if value { "-o" } else { "-c" }]).map(|_| ())
}

struct Modes {
    last_text: Option<bool>,
    text_active: bool,
    focused: bool,
}

impl Modes {
    fn sync(&mut self, text: bool, read: impl FnOnce() -> Option<bool>) -> Option<bool> {
        if !self.focused || self.last_text == Some(text) {
            return None;
        }
        let previous = self.last_text.replace(text);
        let current = read()?;
        // Only leaving a text field updates the preference. Rechecking a
        // command screen after a focus change must not erase it.
        if previous == Some(true) {
            self.text_active = current;
        }
        let desired = text && self.text_active;
        (current != desired).then_some(desired)
    }

    fn observe_focus(&mut self, event: &Event) {
        match event {
            Event::FocusLost => self.focused = false,
            Event::FocusGained => {
                self.focused = true;
                if self.last_text == Some(false) {
                    self.last_text = None;
                }
            }
            _ => {}
        }
    }
}

/// Owns focus reporting and the input state to restore on terminal teardown.
pub(super) struct InputMethod {
    backend: Backend,
    modes: Modes,
}

impl InputMethod {
    /// Select the paired SSH client or a local Fcitx5 input context.
    pub(super) fn detect() -> Option<Self> {
        if !io::stdin().is_terminal()
            || !io::stdout().is_terminal()
            || std::env::var_os("TESHI_TUI_RUNNER").is_some()
        {
            return None;
        }
        let prefer_active = match std::env::var("TESHI_IME").as_deref() {
            Ok("active") => true,
            Ok("auto") | Err(std::env::VarError::NotPresent) => false,
            _ => return None,
        };
        let (backend, text_active) = if crate::osc52::in_ssh_session() {
            let token = bridge_token(std::env::var("TESHI_IME_BRIDGE").ok()?)?;
            (Backend::Ssh { token }, false)
        } else {
            if std::env::var_os("WAYLAND_DISPLAY").is_none()
                && std::env::var_os("DISPLAY").is_none()
            {
                return None;
            }
            let initial = active()?;
            (Backend::Local { initial }, initial || prefer_active)
        };
        execute!(io::stdout(), EnableFocusChange).ok()?;
        Some(Self {
            backend,
            modes: Modes {
                last_text: None,
                text_active,
                focused: true,
            },
        })
    }

    /// Observe focus even if an overlay consumes the event.
    pub(super) fn observe_focus(&mut self, event: &Event) {
        if let Backend::Ssh { token } = &self.backend {
            match event {
                Event::FocusLost => emit(token, 'B'),
                Event::FocusGained => emit(token, 'F'),
                _ => {}
            }
        }
        self.modes.observe_focus(event);
    }

    /// Only a change of keyboard ownership can invoke the external helper.
    pub(super) fn sync(&mut self, app: &App) {
        let text = text_focused(app);
        match &self.backend {
            Backend::Local { .. } => {
                if let Some(desired) = self.modes.sync(text, active) {
                    let _ = set_active(desired);
                }
            }
            Backend::Ssh { token } => {
                if self.modes.focused && self.modes.last_text.replace(text) != Some(text) {
                    emit(token, if text { 'T' } else { 'N' });
                }
            }
        }
    }
}

impl Drop for InputMethod {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableFocusChange);
        match &self.backend {
            Backend::Ssh { token } => emit(token, 'Q'),
            Backend::Local { initial } => {
                if self.modes.focused && active() == Some(!*initial) {
                    let _ = set_active(*initial);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_length_hex_tokens_can_reach_terminal_output() {
        let token = "0123456789abcdef".repeat(2);
        assert_eq!(bridge_token(token.clone()), Some(token));
        assert_eq!(bridge_token(String::new()), None);
        assert_eq!(bridge_token(format!("{}\x07", "0".repeat(31))), None);
    }

    #[test]
    fn command_mode_remembers_manual_switches_without_polling_while_typing() {
        let mut modes = Modes {
            last_text: None,
            text_active: true,
            focused: true,
        };
        assert_eq!(modes.sync(false, || Some(true)), Some(false));
        assert_eq!(modes.sync(true, || Some(false)), Some(true));
        assert_eq!(modes.sync(true, || panic!("polled during typing")), None);

        // The user switched to Latin while typing.
        assert_eq!(modes.sync(false, || Some(false)), None);
        assert_eq!(modes.sync(true, || Some(false)), None);
        // The next manual switch to Pinyin should stick as well.
        assert_eq!(modes.sync(false, || Some(true)), Some(false));
        assert_eq!(modes.sync(true, || Some(false)), Some(true));
    }

    #[test]
    fn focus_loss_and_unavailable_context_do_not_overwrite_the_saved_choice() {
        let mut modes = Modes {
            last_text: Some(false),
            text_active: true,
            focused: true,
        };
        modes.observe_focus(&Event::FocusLost);
        assert_eq!(modes.sync(true, || panic!("queried another window")), None);
        modes.observe_focus(&Event::FocusGained);
        assert_eq!(modes.sync(false, || Some(false)), None);
        assert_eq!(modes.sync(true, || Some(false)), Some(true));
        assert_eq!(modes.sync(false, || None), None);
        assert_eq!(modes.sync(false, || panic!("retried during redraw")), None);
        assert_eq!(modes.sync(true, || Some(false)), Some(true));
    }

    #[test]
    fn text_entry_follows_the_active_pane_and_modal() {
        let mut app = App::from_args().unwrap();
        app.active_tab = MainTab::Requirements;
        app.authoring_ui.focus = RequirementsFocus::Editor;
        for (mode, text) in [
            (RequirementsEditorMode::Preview, false),
            (RequirementsEditorMode::Browse, false),
            (RequirementsEditorMode::VisualChar, false),
            (RequirementsEditorMode::VisualLine, false),
            (RequirementsEditorMode::Insert, true),
        ] {
            app.authoring_ui.editor_mode = mode;
            assert_eq!(text_focused(&app), text, "{mode:?}");
        }
        app.active_tab = MainTab::Explore;
        assert!(!text_focused(&app));
        app.feature_browser.searching = true;
        assert!(text_focused(&app));
        app.feature_browser.searching = false;
        app.explore_edit_mode = true;
        app.step_input_active = true;
        assert!(text_focused(&app));
        app.step_input_active = false;
        assert!(!text_focused(&app));

        app.active_tab = MainTab::TestPoints;
        app.test_points_ui.editing = true;
        assert!(text_focused(&app));
        app.active_tab = MainTab::MindMap;
        app.mindmap_focus = MindMapFocus::Main;
        app.ai_input_focused = true;
        assert!(!text_focused(&app));
        app.mindmap_focus = MindMapFocus::AiPanel;
        assert!(text_focused(&app));
        app.active_tab = MainTab::Ai;
        assert!(text_focused(&app));
        app.quit_pending_confirm = true;
        assert!(!text_focused(&app));
        app.quit_pending_confirm = false;
        app.help_guide.active = true;
        assert!(!text_focused(&app));
        app.help_guide.search_active = true;
        assert!(text_focused(&app));
        app.help_guide.active = false;
        app.command_line = Some(Default::default());
        assert!(!text_focused(&app));
    }
}
