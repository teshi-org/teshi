//! Conversation-local bottom controls and a keyboard-accessible ACP picker.

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use std::{
        collections::HashMap,
        path::PathBuf,
        time::{Duration, Instant},
    };

    fn app_with_agent() -> (App, tempfile::TempDir, tempfile::TempDir) {
        configured_app(true)
    }

    fn configured_app(connect: bool) -> (App, tempfile::TempDir, tempfile::TempDir) {
        configured_mode(connect, "settings")
    }

    fn configured_mode(connect: bool, mode: &str) -> (App, tempfile::TempDir, tempfile::TempDir) {
        let project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();
        let feature = project.path().join("sample.feature");
        std::fs::write(&feature, "Feature: Sample\n").unwrap();
        let mut app = App::from_file(
            &feature,
            crate::config::load_config().unwrap(),
            store.path().to_path_buf(),
        )
        .unwrap();
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
        app.agent_mut().backend = teshi_agent_runtime::backend::AgentBackendRuntime::new(
            teshi_agent::backend::AgentBackendKind::Acp,
            1,
        );
        app.agent_mut()
            .backend
            .configure_acp(teshi_agent_runtime::backend::AcpBackendConfig::new(
                teshi_acp::AcpAgentCommand {
                    program: PathBuf::from(if cfg!(windows) { "python" } else { "python3" }),
                    args: vec![script.display().to_string(), mode.into()],
                    cwd: project.path().to_path_buf(),
                    env: HashMap::new(),
                },
            ))
            .unwrap();
        if !connect {
            return (app, project, store);
        }
        app.agent_mut().backend.connect_acp().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.agent().backend.acp_controls().unwrap().ready {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        (app, project, store)
    }

    fn wait_for_setting(app: &App) -> teshi_agent_runtime::AcpControls {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let state = app.agent().backend.acp_controls().unwrap();
            if !state.pending {
                return state;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn approval_command_changes_remote_policy_and_retains_rejected_value() {
        let (mut app, _project, _store) = configured_mode(true, "settings_approval");
        let original = app.agent().backend.acp_controls().unwrap();
        app.execute_slash_command("approval").unwrap();
        assert!(!app.approval_panel_active);
        let picker = app.agent().acp_controls_ui.picker.as_ref().unwrap();
        assert_eq!(picker.option.as_ref().unwrap().id, "approval_policy");
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let changed = wait_for_setting(&app);
        assert_eq!(changed.config.approval_options()[0].current, "auto");
        assert_eq!(changed.session_id, original.session_id);
        assert_eq!(changed.policy, original.policy);
        assert_eq!(
            app.approval_mode,
            teshi_agent::approval::ApprovalMode::Manual
        );
        app.execute_slash_command("approval").unwrap();
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let rejected = wait_for_setting(&app);
        assert_eq!(rejected.config.approval_options()[0].current, "auto");
        assert!(
            rejected
                .error
                .as_deref()
                .unwrap()
                .contains("setting rejected")
        );
    }

    #[test]
    fn approval_command_supports_legacy_modes() {
        let (mut app, _project, _store) = configured_mode(true, "approval_legacy");
        app.execute_slash_command("approve").unwrap();
        assert_eq!(
            app.agent()
                .acp_controls_ui
                .picker
                .as_ref()
                .unwrap()
                .option
                .as_ref()
                .unwrap()
                .route,
            teshi_acp::session_config::ConfigRoute::Mode
        );
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            wait_for_setting(&app).config.approval_options()[0].current,
            "auto"
        );
    }

    #[test]
    fn approval_command_waits_for_discovery_and_multiple_options_stay_filtered() {
        let (mut app, _project, _store) = configured_mode(false, "settings_approval_delayed");
        app.execute_slash_command("approval").unwrap();
        assert!(
            app.agent()
                .acp_controls_ui
                .picker
                .as_ref()
                .unwrap()
                .option
                .is_none()
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while app
            .agent()
            .acp_controls_ui
            .picker
            .as_ref()
            .unwrap()
            .option
            .is_none()
        {
            assert!(Instant::now() < deadline);
            app.refresh_acp_controls();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            app.agent()
                .acp_controls_ui
                .picker
                .as_ref()
                .unwrap()
                .option
                .as_ref()
                .unwrap()
                .id,
            "approval_policy"
        );
        let (mut app, _project, _store) = configured_mode(true, "settings_approval_multiple");
        app.execute_slash_command("app").unwrap();
        let picker = app.agent().acp_controls_ui.picker.as_ref().unwrap();
        assert!(picker.option.is_none());
        assert_eq!(
            picker
                .scope
                .options(&app.agent().backend.acp_controls().unwrap().config)
                .len(),
            2
        );
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            app.agent()
                .acp_controls_ui
                .picker
                .as_ref()
                .unwrap()
                .option
                .as_ref()
                .unwrap()
                .id,
            "permissions"
        );
    }

    #[test]
    fn unavailable_remote_approval_is_visible_and_local_policy_remains_accessible() {
        let (mut app, _project, _store) = app_with_agent();
        app.execute_slash_command("approval").unwrap();
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| render_picker(frame, &mut app))
            .unwrap();
        let content: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(content.contains("does not advertise approval"), "{content}");
        assert!(!app.approval_panel_active);
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.execute_slash_command("approval local").unwrap();
        assert!(app.approval_panel_active);
        app.approval_panel_active = false;
        app.agent_mut().backend = teshi_agent_runtime::backend::AgentBackendRuntime::new(
            teshi_agent::backend::AgentBackendKind::Native,
            1,
        );
        app.execute_slash_command("approval").unwrap();
        assert!(app.approval_panel_active);
    }

    #[test]
    fn browsing_chat_does_not_connect_until_settings_are_explicitly_opened() {
        let (mut app, _project, _store) = configured_app(false);
        for tab in [
            crate::app::MainTab::Explore,
            crate::app::MainTab::Ai,
            crate::app::MainTab::MindMap,
            crate::app::MainTab::Ai,
        ] {
            app.active_tab = tab;
            app.mindmap_ai_panel_visible = true;
            app.poll_llm_events();
            assert!(!app.agent().acp_controls_ui.discovery_started);
            assert!(!app.agent().backend.is_connected());
            assert!(!app.agent().backend.acp_controls().unwrap().ready);
        }
        app.open_acp_controls(None);
        assert!(app.agent().acp_controls_ui.discovery_started);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.agent().backend.acp_controls().unwrap().ready {
            assert!(Instant::now() < deadline);
            app.refresh_acp_controls();
            std::thread::sleep(Duration::from_millis(10));
        }
        let state = app.agent().backend.acp_controls().unwrap();
        app.refresh_acp_controls();
        assert_eq!(
            app.agent().backend.acp_controls().unwrap().revision,
            state.revision
        );
        assert!(!state.config.options.is_empty());
        assert!(app.agent().acp_controls_ui.picker.is_some());
        assert!(app.agent().messages().is_empty());
    }

    #[test]
    fn input_focus_connects_without_starting_a_turn_on_both_chat_surfaces() {
        use crate::{
            app::{AiStatus, ClickableRegion, MainTab, MindMapFocus},
            keymap::Action,
        };
        for tab in [MainTab::Ai, MainTab::MindMap] {
            for mouse in [false, true] {
                let (mut app, _project, _store) = configured_app(false);
                app.active_tab = tab;
                app.mindmap_ai_panel_visible = true;
                app.mindmap_focus = MindMapFocus::AiPanel;
                app.ai_input_focused = false;
                if mouse {
                    let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
                    terminal
                        .draw(|frame| crate::ui::render(frame, &mut app))
                        .unwrap();
                    let rect = app
                        .clickable_regions
                        .iter()
                        .find_map(|region| match region {
                            ClickableRegion::ChatInput { rect } => Some(*rect),
                            _ => None,
                        })
                        .expect("visible chat input");
                    app.handle_mouse_event(
                        MouseEventKind::Down(MouseButton::Left),
                        rect.x + 1,
                        rect.y + 1,
                        KeyModifiers::NONE,
                    )
                    .unwrap();
                } else {
                    app.handle_action(Action::AiFocusInput).unwrap();
                }
                assert!(app.ai_input_focused);
                let deadline = Instant::now() + Duration::from_secs(5);
                while !app.agent().backend.acp_controls().unwrap().ready {
                    assert!(Instant::now() < deadline);
                    app.poll_llm_events();
                    std::thread::sleep(Duration::from_millis(10));
                }
                let connected = app.agent().backend.acp_controls().unwrap();
                assert!(app.agent().messages().is_empty());
                assert_eq!(app.agent().status, AiStatus::Idle);
                assert_eq!(
                    app.agent().backend.status(),
                    teshi_agent::backend::AgentBackendStatus::Idle
                );
                app.handle_action(Action::AiBlurInput).unwrap();
                app.handle_action(Action::AiFocusInput).unwrap();
                assert_eq!(
                    app.agent().backend.acp_controls().unwrap().session_id,
                    connected.session_id
                );
                app.agent_mut().backend.start().unwrap();
                app.agent_mut().status = AiStatus::Waiting;
                app.agent_mut().partial_response_mut().push_str("streaming");
                app.handle_action(Action::AiFocusInput).unwrap();
                assert_eq!(app.agent().status, AiStatus::Waiting);
                assert_eq!(app.agent().partial_response(), "streaming");
            }
        }
    }

    #[test]
    fn switching_and_closing_conversations_preserves_focused_connection() {
        use crate::keymap::Action;
        let (mut app, _project, _store) = configured_app(false);
        let (mut other, _other_project, _other_store) = configured_app(false);
        app.agents.push(other.agents.remove(0));
        app.ai_input_focused = true;
        app.handle_action(Action::AgentSelect(1)).unwrap();
        assert!(app.agent().backend.is_connected());
        assert!(!app.agents[0].backend.is_connected());
        app.handle_action(Action::AgentClose).unwrap();
        app.handle_action(Action::DeleteConfirm).unwrap();
        assert!(app.ai_input_focused);
        assert!(app.agent().backend.is_connected());
        assert!(app.agent().messages().is_empty());
        assert_eq!(app.agent().status, crate::app::AiStatus::Idle);
    }

    #[test]
    fn discovery_animation_rotates_and_is_visible_in_the_bar() {
        assert_ne!(
            loading_frame(Duration::ZERO),
            loading_frame(Duration::from_millis(120))
        );
        let (mut app, _project, _store) = configured_app(false);
        app.agent_mut().acp_controls_ui.discovery_started = true;
        let mut terminal = Terminal::new(TestBackend::new(40, 4)).unwrap();
        terminal
            .draw(|frame| render_bar(frame, &mut app, Rect::new(0, 2, 40, 1)))
            .unwrap();
        let content: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(content.contains("◐ Loading"), "{content}");
        assert!(
            app.has_active_animation(),
            "ACP discovery spinner must keep the event loop animating until ready"
        );
        app.agent_mut().acp_controls_ui.discovery_error = Some("failed".into());
        assert!(
            !app.has_active_animation(),
            "errored ACP discovery should stop periodic animation redraws"
        );
    }

    #[test]
    fn refresh_acp_controls_reports_async_readiness_transition() {
        let (mut app, _project, _store) = configured_app(false);
        assert!(
            !app.has_active_animation(),
            "passive disconnected ACP thread must stay idle"
        );
        // Prime initial snapshot observation.
        let _ = app.refresh_acp_controls();
        assert!(
            !app.refresh_acp_controls(),
            "unchanged ACP snapshot should not force idle redraws"
        );
        app.connect_acp_on_input_focus();
        assert!(
            app.agent().acp_controls_ui.discovery_started,
            "focusing chat input must start ACP discovery"
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_change = false;
        while !app
            .agent()
            .backend
            .acp_controls()
            .is_some_and(|state| state.ready)
        {
            assert!(Instant::now() < deadline, "ACP discovery timed out");
            saw_change |= app.refresh_acp_controls();
            std::thread::sleep(Duration::from_millis(10));
        }
        saw_change |= app.refresh_acp_controls();
        assert!(
            saw_change,
            "reaching ACP ready state must trigger a polled redraw"
        );
        assert!(
            !app.has_active_animation(),
            "ready ACP thread should stop animating"
        );
        assert!(
            !app.refresh_acp_controls(),
            "steady ready ACP state should not force repeated redraws"
        );
    }

    #[test]
    fn opening_restore_error_preserves_it_and_wraps_the_message() {
        let (mut app, project, _store) = app_with_agent();
        let preference = project.path().join("model.json");
        std::fs::write(&preference, "\"b\"").unwrap();
        let mut config =
            teshi_agent_runtime::backend::AcpBackendConfig::new(teshi_acp::AcpAgentCommand {
                program: PathBuf::from(if cfg!(windows) { "python" } else { "python3" }),
                args: vec![
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py")
                        .display()
                        .to_string(),
                    "settings_timeout".into(),
                ],
                cwd: project.path().into(),
                env: HashMap::new(),
            });
        config.model_preference_path = Some(preference);
        config.client.request_timeout = Duration::from_millis(200);
        app.agent_mut().backend.configure_acp(config).unwrap();
        app.agent_mut().backend.connect_acp().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.agent().backend.acp_controls().unwrap().error.is_none() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        let before = app.agent().backend.acp_controls().unwrap();
        app.open_acp_controls(None);
        let after = app.agent().backend.acp_controls().unwrap();
        assert_eq!(before.revision, after.revision);
        assert_eq!(before.error, after.error);
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| render_picker(frame, &mut app))
            .unwrap();
        let content: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(content.contains("timed out"), "{content}");
    }

    #[test]
    fn controls_click_keyboard_and_narrow_overflow() {
        let (mut app, _project, _store) = app_with_agent();
        app.agent_mut().selected_acp_id = Some("模型 Agent".into());
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| render_bar(frame, &mut app, Rect::new(0, 22, 100, 1)))
            .unwrap();
        let (rect, _) = app
            .agent()
            .acp_controls_ui
            .regions
            .iter()
            .find(|(_, t)| matches!(t, Target::Option(id) if id == "model"))
            .unwrap()
            .clone();
        assert!(app.handle_acp_controls_mouse(
            MouseEventKind::Down(MouseButton::Left),
            rect.x,
            rect.y
        ));
        assert_eq!(
            app.agent()
                .acp_controls_ui
                .picker
                .as_ref()
                .unwrap()
                .option
                .as_ref()
                .unwrap()
                .id,
            "model"
        );
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.agent().backend.acp_controls().unwrap().pending {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            app.agent().backend.acp_controls().unwrap().config.options[0].current,
            "b"
        );
        terminal
            .draw(|frame| render_bar(frame, &mut app, Rect::new(0, 22, 12, 1)))
            .unwrap();
        let (rect, _) = app
            .agent()
            .acp_controls_ui
            .regions
            .iter()
            .find(|(_, t)| matches!(t, Target::Settings))
            .unwrap()
            .clone();
        assert!(rect.right() <= 12);
        app.handle_acp_controls_mouse(MouseEventKind::Down(MouseButton::Left), rect.x, rect.y);
        terminal
            .draw(|frame| render_picker(frame, &mut app))
            .unwrap();
        assert!(
            app.agent()
                .acp_controls_ui
                .picker
                .as_ref()
                .unwrap()
                .option
                .is_none()
        );
        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.agent().acp_controls_ui.picker.is_none());
    }

    #[test]
    fn settings_affordance_pins_to_the_right_edge_of_the_left_cluster() {
        let (mut app, _project, _store) = app_with_agent();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.agent().backend.acp_controls().is_some_and(|s| s.ready) {
            assert!(Instant::now() < deadline);
            app.poll_llm_events();
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut terminal = Terminal::new(TestBackend::new(60, 24)).unwrap();
        terminal
            .draw(|frame| render_bar(frame, &mut app, Rect::new(0, 0, 60, 1)))
            .unwrap();
        let regions = app.agent().acp_controls_ui.regions.clone();
        let agent = regions
            .iter()
            .find(|(_, t)| matches!(t, Target::Agent))
            .map(|(r, _)| *r)
            .unwrap();
        let gear = regions
            .iter()
            .find(|(_, t)| matches!(t, Target::Settings))
            .map(|(r, _)| *r)
            .unwrap();
        // The settings gear owns the right edge of the left content cluster.
        assert_eq!(gear.right(), 60);
        // Agent identity stays leftmost; option chips sit between the two.
        assert_eq!(agent.x, 0);
        let mut saw_option = false;
        for (rect, target) in &regions {
            if matches!(target, Target::Option(_)) {
                saw_option = true;
                assert!(
                    rect.x > agent.right(),
                    "option chip must follow the agent chip"
                );
                assert!(
                    rect.right() < gear.x,
                    "option chip must stay left of the pinned gear"
                );
            }
        }
        assert!(saw_option, "settings mode exposes option chips");

        // Narrow bar: option chips overflow away, but the gear stays pinned at
        // the right edge and remains clickable (doc-8 overflow expectation).
        let mut narrow = Terminal::new(TestBackend::new(20, 24)).unwrap();
        narrow
            .draw(|frame| render_bar(frame, &mut app, Rect::new(0, 0, 20, 1)))
            .unwrap();
        let gear = app
            .agent()
            .acp_controls_ui
            .regions
            .iter()
            .find(|(_, t)| matches!(t, Target::Settings))
            .map(|(r, _)| *r)
            .unwrap();
        assert_eq!(gear.right(), 20);
        assert!(app.handle_acp_controls_mouse(
            MouseEventKind::Down(MouseButton::Left),
            gear.x,
            gear.y
        ));
        let picker = app.agent().acp_controls_ui.picker.as_ref().unwrap();
        assert!(picker.option.is_none(), "gear opens the settings picker");
    }

    #[test]
    fn auth_required_chip_and_picker_authenticate_and_recover_idle() {
        let (mut app, _project, _store) = configured_mode(false, "auth_required");
        app.agent_mut().backend.connect_acp().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app
            .agent()
            .backend
            .acp_controls()
            .is_some_and(|s| s.auth_required)
        {
            assert!(Instant::now() < deadline);
            app.poll_llm_events();
            std::thread::sleep(Duration::from_millis(10));
        }

        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| render_bar(frame, &mut app, Rect::new(0, 22, 100, 1)))
            .unwrap();
        let bar_text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(bar_text.contains("Auth required"), "{bar_text}");
        assert!(
            app.agent()
                .acp_controls_ui
                .regions
                .iter()
                .any(|(_, t)| matches!(t, Target::Auth)),
            "Auth required chip must register Target::Auth"
        );

        app.execute_slash_command("auth").unwrap();
        assert!(!app.auth_panel_active);
        let picker = app
            .agent()
            .acp_controls_ui
            .picker
            .as_ref()
            .expect("auth picker should open");
        assert!(matches!(picker.scope, PickerScope::Auth));

        terminal
            .draw(|frame| render_picker(frame, &mut app))
            .unwrap();
        let picker_text: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(picker_text.contains("ACP authentication"), "{picker_text}");
        assert!(picker_text.contains("OAuth"), "{picker_text}");
        assert!(picker_text.contains("API Token"), "{picker_text}");
        assert!(picker_text.contains("Browser login"), "{picker_text}");

        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll_llm_events();
            let state = app.agent().backend.acp_controls().unwrap();
            if state.ready && !state.auth_required {
                break;
            }
            assert!(Instant::now() < deadline, "auth recovery timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(app.agent().status, crate::app::AiStatus::Idle);
    }

    #[test]
    fn refresh_acp_controls_preserves_error_status_when_not_recovering_from_auth() {
        let (mut app, _project, _store) = configured_app(true);
        app.agent_mut().status = crate::app::AiStatus::Error;
        app.status = "Turn failed: backend error".into();

        app.refresh_acp_controls();

        assert_eq!(
            app.agent().status,
            crate::app::AiStatus::Error,
            "normal turn errors must not be cleared as if auth just recovered"
        );
        assert_eq!(app.status, "Turn failed: backend error");
    }

    #[test]
    fn open_acp_approvals_keeps_auth_scope_while_auth_required() {
        let (mut app, _project, _store) = configured_mode(false, "auth_required");
        app.open_acp_controls(None);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll_llm_events();
            if app
                .agent()
                .backend
                .acp_controls()
                .is_some_and(|s| s.auth_required)
            {
                break;
            }
            assert!(Instant::now() < deadline, "auth_required timed out");
            std::thread::sleep(Duration::from_millis(10));
        }

        app.open_acp_approvals();
        assert!(
            matches!(
                app.agent()
                    .acp_controls_ui
                    .picker
                    .as_ref()
                    .map(|p| &p.scope),
                Some(PickerScope::Auth)
            ),
            "approvals picker must stay on Auth scope while authentication is required"
        );

        app.handle_acp_controls_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert!(
            app.agent().acp_controls_ui.picker.is_none(),
            "Left in Auth picker should close instead of reopening settings"
        );
    }
}

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};
use teshi_acp::session_config::{ConfigOption, SessionConfig};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{app::App, theme};

#[derive(Debug, Clone)]
enum Target {
    Settings,
    Auth,
    Option(String),
    Agent,
    Row(usize),
    Back,
    Close,
}

#[derive(Debug, Clone)]
enum PickerScope {
    Settings,
    Approvals,
    Auth,
}

impl PickerScope {
    fn options<'a>(&self, config: &'a SessionConfig) -> Vec<&'a ConfigOption> {
        match self {
            Self::Settings => config.options.iter().collect(),
            Self::Approvals => config.approval_options(),
            Self::Auth => Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct Picker {
    scope: PickerScope,
    option: Option<ConfigOption>,
    revision: u64,
    selected: usize,
    error: Option<String>,
}

/// Snapshot of ACP control fields that affect rendered chrome when changed asynchronously.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ObservedControls {
    revision: u64,
    ready: bool,
    pending: bool,
    auth_required: bool,
    error: Option<String>,
    policy: Option<teshi_acp::PermissionPolicy>,
}

impl ObservedControls {
    fn from_state(state: &teshi_agent_runtime::AcpControls) -> Self {
        Self {
            revision: state.revision,
            ready: state.ready,
            pending: state.pending,
            auth_required: state.auth_required,
            error: state.error.clone(),
            policy: state.policy,
        }
    }
}

/// UI state belongs to its conversation, preventing cross-session picker replies.
#[derive(Debug, Default)]
pub(crate) struct ControlsUi {
    picker: Option<Picker>,
    regions: Vec<(Rect, Target)>,
    pub(crate) discovery_started: bool,
    animation_started: Option<std::time::Instant>,
    pub(crate) discovery_error: Option<String>,
    awaiting_auth_recovery: bool,
    last_observed: Option<ObservedControls>,
}

impl ControlsUi {
    /// Record a connection requested by a user action, never by panel visibility.
    pub(crate) fn begin_connection(&mut self) {
        self.discovery_started = true;
        self.animation_started = Some(std::time::Instant::now());
        self.discovery_error = None;
        self.awaiting_auth_recovery = false;
    }

    /// Whether the ACP status bar or settings picker is currently rendering a loading spinner,
    /// without cloning the full `AcpControls` snapshot.
    pub(crate) fn is_backend_animating(
        &self,
        backend: &teshi_agent_runtime::backend::AgentBackendRuntime,
    ) -> bool {
        backend.acp_controls_animating(self.discovery_started, self.discovery_error.is_none())
    }

    /// Whether settings own text/paste input ahead of the underlying chat.
    pub(crate) fn picker_active(&self) -> bool {
        self.picker.is_some()
    }

    pub(crate) fn clear_regions(&mut self) {
        self.regions.clear();
    }
}

impl App {
    /// Prepare ACP once when the user enters the input, preserving startup errors.
    pub(crate) fn connect_acp_on_input_focus(&mut self) {
        // A failed attempt stays visible until the user explicitly reconnects.
        if !self.agent().acp_controls_ui.discovery_started {
            self.connect_acp_controls();
        }
    }

    pub(crate) fn refresh_acp_controls(&mut self) -> bool {
        let mut changed = false;
        // Track whether this thread entered an auth-required gate so only real
        // auth recovery clears AiStatus::Error and sets the auth-ready banner.
        let state = self.agent().effective_acp_controls();
        let observed = state.as_ref().map(ObservedControls::from_state);
        if self.agent().acp_controls_ui.last_observed != observed {
            self.agent_mut().acp_controls_ui.last_observed = observed;
            changed = true;
        }
        if let Some(state) = state {
            if state.auth_required {
                self.agent_mut().acp_controls_ui.awaiting_auth_recovery = true;
            } else if state.ready && state.error.is_none() {
                if let Some(model) = state
                    .config
                    .options
                    .iter()
                    .find(|o| o.category.as_deref() == Some("model") || o.id == "model")
                    .map(|o| o.current.clone())
                    .filter(|v| !v.is_null())
                    && self.agent().acp_model.as_ref() != Some(&model)
                {
                    self.agent_mut().acp_model = Some(model);
                }
                if self.agent().acp_controls_ui.awaiting_auth_recovery {
                    self.agent_mut().acp_controls_ui.awaiting_auth_recovery = false;
                    if self.agent().status == crate::app::AiStatus::Error {
                        self.agent_mut().status = crate::app::AiStatus::Idle;
                        self.agent_mut().clear_ai_error();
                        self.agent_mut().acp_controls_ui.discovery_error = None;
                        self.status = "ACP agent authenticated and ready".into();
                        changed = true;
                    }
                }
                if self
                    .agent()
                    .acp_controls_ui
                    .picker
                    .as_ref()
                    .is_some_and(|p| matches!(p.scope, PickerScope::Auth))
                {
                    self.agent_mut().acp_controls_ui.picker = None;
                    changed = true;
                }
            }
        }
        // Polling updates an existing picker; displaying chat never connects it.
        self.refresh_acp_approval_picker();
        changed
    }

    /// Whether `TESHI_ACP_PERMISSION_POLICY=auto` is currently overriding the active ACP thread.
    pub(crate) fn is_acp_policy_env_overridden(&self) -> bool {
        self.agent().effective_acp_controls().is_some() && acp_policy_env_forced_auto()
    }

    pub(crate) fn effective_approval_mode(&self) -> teshi_agent::approval::ApprovalMode {
        use teshi_agent::approval::ApprovalMode;
        if self.is_acp_policy_env_overridden() {
            return ApprovalMode::Auto;
        }
        match self.agent().effective_acp_controls().and_then(|s| s.policy) {
            Some(teshi_acp::PermissionPolicy::Manual) => ApprovalMode::Manual,
            Some(teshi_acp::PermissionPolicy::Auto) => ApprovalMode::Auto,
            Some(teshi_acp::PermissionPolicy::Bypass) => ApprovalMode::Bypass,
            None => self.thread_approval_mode(self.selected_agent),
        }
    }

    /// Approval mode governing one conversation: its ACP agent's remembered
    /// mode when present, otherwise the application-wide mode.
    pub(crate) fn thread_approval_mode(&self, index: usize) -> teshi_agent::approval::ApprovalMode {
        self.agents
            .get(index)
            .and_then(|thread| thread.acp_approval)
            .unwrap_or(self.approval_mode)
    }

    /// Apply a local approval choice to the current conversation.
    ///
    /// Installed ACP agents remember it per agent for their future sessions;
    /// their other open conversations keep their current mode. Backends without
    /// an agent identity change the application-wide mode instead.
    pub(crate) fn select_approval_mode(&mut self, mode: teshi_agent::approval::ApprovalMode) {
        let index = self.selected_agent;
        let old = self.thread_approval_mode(index);
        self.approval_panel_active = false;
        self.status = format!(
            "Approval: {} → {} ({})",
            old.display_name(),
            mode.display_name(),
            mode.description()
        );
        let thread = &self.agents[index];
        let path = if thread.backend.kind() == teshi_agent::backend::AgentBackendKind::Acp {
            thread.acp_preference_path("approval-preferences")
        } else {
            Ok(None)
        };
        match path {
            Ok(Some(path)) => {
                self.agents[index].acp_approval = Some(mode);
                if let Err(error) = teshi_engine::write_atomic(&path, &mode) {
                    self.status = format!(
                        "Approval set to {}, but saving its preference failed: {error}",
                        mode.display_name()
                    );
                }
            }
            Ok(None) => {
                self.agents[index].acp_approval = None;
                self.approval_mode = mode;
            }
            Err(error) => {
                self.agents[index].acp_approval = Some(mode);
                self.status = format!(
                    "Approval set to {}, but its preference location is unavailable: {error}",
                    mode.display_name()
                );
            }
        }
        if self.is_daemon_mode() {
            self.daemon_set_approval_mode(index, mode);
        }
        self.sync_acp_policy();
        if self.is_daemon_mode() {
            let policy = if acp_policy_env_forced_auto() {
                teshi_acp::PermissionPolicy::Auto
            } else {
                match self.thread_approval_mode(index) {
                    teshi_agent::approval::ApprovalMode::Manual => {
                        teshi_acp::PermissionPolicy::Manual
                    }
                    teshi_agent::approval::ApprovalMode::Auto => teshi_acp::PermissionPolicy::Auto,
                    teshi_agent::approval::ApprovalMode::Bypass => {
                        teshi_acp::PermissionPolicy::Bypass
                    }
                }
            };
            if let Some(controls) = self.agents[index].mirrored_acp_controls.as_mut() {
                controls.policy = Some(policy);
            }
        }
    }
    pub(crate) fn connect_acp_controls(&mut self) {
        // A failed discovery stays inspectable instead of restarting every frame.
        self.agent_mut().backend_selected = true;
        self.agent_mut().acp_controls_ui.begin_connection();
        let index = self.selected_agent;
        if self.is_daemon_mode() {
            if !self.daemon_connect_acp(index) {
                self.agent_mut().acp_controls_ui.discovery_error =
                    Some("Agent daemon session is not ready".into());
            }
            return;
        }
        if !self.ensure_agent_backend(index) {
            self.agent_mut().acp_controls_ui.discovery_error = Some(self.status.clone());
        } else if let Err(error) = self.agents[index].backend.connect_acp() {
            self.status = error.to_string();
            self.agent_mut().acp_controls_ui.discovery_error = Some(error.to_string());
        }
    }

    pub(crate) fn open_acp_controls(&mut self, id: Option<String>) {
        if self.agent().effective_acp_controls().is_none() {
            self.status = "Select an ACP agent with /agent first".into();
            return;
        }
        // Opening an error must preserve it for inspection. Reconnecting here
        // would clear the failed snapshot before the picker can display it.
        if !self
            .agent()
            .effective_acp_controls()
            .is_some_and(|s| s.ready || s.pending || s.error.is_some())
        {
            self.connect_acp_controls();
        }
        let Some(state) = self.agent().effective_acp_controls() else {
            return;
        };
        if id.is_none() && state.auth_required && !state.auth_methods.is_empty() {
            self.open_acp_auth();
            return;
        }
        let option = id.and_then(|id| state.config.options.iter().find(|o| o.id == id).cloned());
        let selected = option
            .as_ref()
            .and_then(|o| o.choices.iter().position(|c| c.value == o.current))
            .unwrap_or(0);
        self.agent_mut().acp_controls_ui.picker = Some(Picker {
            scope: PickerScope::Settings,
            option,
            revision: state.revision,
            selected,
            error: None,
        });
    }

    /// Open the interactive `authMethods` picker for an ACP session awaiting authentication.
    pub(crate) fn open_acp_auth(&mut self) {
        let Some(state) = self.agent().effective_acp_controls() else {
            self.status = "Select an ACP agent with /agent first".into();
            return;
        };
        if state.auth_methods.is_empty() {
            self.open_acp_controls(None);
            return;
        }
        if state.auth_required {
            self.agent_mut().acp_controls_ui.awaiting_auth_recovery = true;
        }
        self.agent_mut().acp_controls_ui.picker = Some(Picker {
            scope: PickerScope::Auth,
            option: None,
            revision: state.revision,
            selected: 0,
            error: None,
        });
    }

    /// Open the current ACP session's advertised approval settings.
    pub(crate) fn open_acp_approvals(&mut self) {
        self.open_acp_controls(None);
        if let Some(picker) = &mut self.agent_mut().acp_controls_ui.picker
            && !matches!(picker.scope, PickerScope::Auth)
        {
            picker.scope = PickerScope::Approvals;
        }
        self.refresh_acp_approval_picker();
    }

    fn refresh_acp_approval_picker(&mut self) {
        if !self
            .agent()
            .acp_controls_ui
            .picker
            .as_ref()
            .is_some_and(|p| matches!(p.scope, PickerScope::Approvals) && p.option.is_none())
        {
            return;
        }
        let Some(state) = self.agent().effective_acp_controls() else {
            return;
        };
        let Some(picker) = &mut self.agent_mut().acp_controls_ui.picker else {
            return;
        };
        if !state.ready || state.pending {
            return;
        }
        // Discovery is asynchronous; keep /approval's intent until the agent's
        // confirmed options arrive, including when it was the first command.
        let options = state.config.approval_options();
        picker.revision = state.revision;
        if let [option] = options.as_slice() {
            picker.selected = option
                .choices
                .iter()
                .position(|c| c.value == option.current)
                .unwrap_or(0);
            picker.option = Some((*option).clone());
        } else {
            picker.selected = picker.selected.min(options.len().saturating_sub(1));
        }
    }

    pub(crate) fn sync_acp_policy(&mut self) {
        use teshi_agent::approval::ApprovalMode;
        let forced_auto = acp_policy_env_forced_auto();
        for index in 0..self.agents.len() {
            // Each conversation follows its own agent's mode, so threads of
            // different agents can hold different policies at once.
            let policy = if forced_auto {
                teshi_acp::PermissionPolicy::Auto
            } else {
                match self.thread_approval_mode(index) {
                    ApprovalMode::Manual => teshi_acp::PermissionPolicy::Manual,
                    ApprovalMode::Auto => teshi_acp::PermissionPolicy::Auto,
                    ApprovalMode::Bypass => teshi_acp::PermissionPolicy::Bypass,
                }
            };
            if self.is_daemon_mode() {
                if self.agents[index]
                    .effective_acp_controls()
                    .and_then(|c| c.policy)
                    .is_some_and(|current| current != policy)
                {
                    self.daemon_set_acp_policy(index, policy);
                }
                continue;
            }
            let thread = &mut self.agents[index];
            if thread
                .backend
                .acp_policy()
                .is_some_and(|current| current != Some(policy))
                && let Err(error) = thread.backend.set_acp_policy(policy)
            {
                self.status = error.to_string();
            }
        }
    }

    fn activate_control(&mut self, target: Target) {
        match target {
            Target::Settings | Target::Back => self.open_acp_controls(None),
            Target::Close => {
                self.agent_mut().acp_controls_ui.picker = None;
            }
            Target::Auth => self.open_acp_auth(),
            Target::Option(id) => self.open_acp_controls(Some(id)),
            Target::Agent => {
                self.agent_mut().acp_controls_ui.picker = None;
                let _ = self.execute_slash_command("agent");
            }
            Target::Row(index) => {
                let Some(picker) = self.agent().acp_controls_ui.picker.clone() else {
                    return;
                };
                if matches!(picker.scope, PickerScope::Auth) {
                    let Some(method) = self
                        .agent()
                        .effective_acp_controls()
                        .and_then(|s| s.auth_methods.get(index).cloned())
                    else {
                        return;
                    };
                    if self.is_daemon_mode() {
                        self.daemon_authenticate_acp(self.selected_agent, method.id.clone());
                        self.agent_mut().acp_controls_ui.awaiting_auth_recovery = true;
                        self.agent_mut().acp_controls_ui.picker = None;
                        self.status = format!("Authenticating with {}...", method.name);
                        return;
                    }
                    match self.agent_mut().backend.authenticate_acp(method.id.clone()) {
                        Ok(()) => {
                            self.agent_mut().acp_controls_ui.awaiting_auth_recovery = true;
                            self.agent_mut().acp_controls_ui.picker = None;
                            self.status = format!("Authenticating with {}...", method.name);
                        }
                        Err(error) => {
                            self.status = error.to_string();
                            if let Some(picker) = &mut self.agent_mut().acp_controls_ui.picker {
                                picker.error = Some(error.to_string());
                            }
                        }
                    }
                    return;
                }
                if let Some(option) = picker.option {
                    let Some(choice) = option.choices.get(index) else {
                        return;
                    };
                    if self.is_daemon_mode() {
                        self.daemon_set_acp_option(
                            self.selected_agent,
                            option.id.clone(),
                            choice.value.clone(),
                            picker.revision,
                        );
                        self.agent_mut().acp_controls_ui.picker = None;
                        self.status = format!("Updating {}...", option.name);
                        return;
                    }
                    match self.agent_mut().backend.set_acp_option(
                        &option.id,
                        choice.value.clone(),
                        picker.revision,
                    ) {
                        Ok(()) => {
                            self.agent_mut().acp_controls_ui.picker = None;
                            self.status = format!("Updating {}...", option.name);
                        }
                        Err(error) => {
                            self.status = error.to_string();
                            if let Some(picker) = &mut self.agent_mut().acp_controls_ui.picker {
                                picker.error = Some(error.to_string());
                            }
                        }
                    }
                } else if let Some(state) = self.agent().effective_acp_controls()
                    && let Some(option) = picker.scope.options(&state.config).get(index)
                {
                    self.open_acp_controls(Some(option.id.clone()));
                    if let Some(current) = &mut self.agent_mut().acp_controls_ui.picker {
                        current.scope = picker.scope;
                    }
                }
            }
        }
    }

    pub(crate) fn handle_acp_controls_key(&mut self, event: KeyEvent) -> bool {
        if self.pending_delete.is_some()
            || self.screenshot.visible
            || self.quit_pending_confirm
            || self.ai_interrupt_confirm
            || self.authoring_ui.overlay_active()
            || self.project_switch.overlay != crate::project_context::SwitchOverlay::None
            || self.workspace_panel.is_active()
            || self.dir_picker.is_active()
            || self.has_acp_permission_prompt()
            || self.has_agent_change_prompt()
            || self.has_external_change_prompt()
            || self.model_panel_active
            || self.session_panel_active
            || self.agent_profile_panel_active
            || self.approval_panel_active
            || self.settings_panel_active
            || self.authoring_ui.requirement_picker_open
            || self.help_guide.active
            || self.composer_editor.is_some()
            || self.history_search.is_some()
        {
            return false;
        }
        if event.code == KeyCode::Char(',')
            && event.modifiers.contains(KeyModifiers::CONTROL)
            && self.agent().effective_acp_controls().is_some()
        {
            self.open_acp_controls(None);
            return true;
        }
        let Some(picker) = self.agent().acp_controls_ui.picker.as_ref() else {
            return false;
        };
        let is_auth_scope = matches!(picker.scope, PickerScope::Auth);
        let count = picker
            .option
            .as_ref()
            .map(|o| o.choices.len())
            .unwrap_or_else(|| {
                self.agent().effective_acp_controls().map_or(0, |s| {
                    if is_auth_scope {
                        s.auth_methods.len()
                    } else {
                        picker.scope.options(&s.config).len()
                    }
                })
            });
        let selected = picker.selected;
        let top = event.code == KeyCode::Home
            || (event.code == KeyCode::Char('g') && self.pending_char == Some('g'));
        let last = event.code == KeyCode::End || event.code == KeyCode::Char('G');
        let page_up = event.code == KeyCode::PageUp
            || (event.code == KeyCode::Char('b') && event.modifiers == KeyModifiers::CONTROL);
        let page_down = event.code == KeyCode::PageDown
            || (event.code == KeyCode::Char('f') && event.modifiers == KeyModifiers::CONTROL);
        if top || last || page_up || page_down {
            if let Some(p) = &mut self.agent_mut().acp_controls_ui.picker {
                p.selected = if top {
                    0
                } else if last {
                    count.saturating_sub(1)
                } else if page_up {
                    selected.saturating_sub(10)
                } else {
                    selected.saturating_add(10).min(count.saturating_sub(1))
                };
            }
            self.pending_char = None;
            return true;
        }
        if event.code == KeyCode::Char('g') && event.modifiers.is_empty() {
            self.pending_char = Some('g');
            return true;
        }
        self.pending_char = None;
        match event.code {
            KeyCode::Esc => {
                self.agent_mut().acp_controls_ui.picker = None;
            }
            KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => {
                if is_auth_scope {
                    self.agent_mut().acp_controls_ui.picker = None;
                } else {
                    self.open_acp_controls(None);
                }
            }
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                self.activate_control(Target::Row(selected))
            }
            KeyCode::Char('a') => self.activate_control(Target::Agent),
            KeyCode::Char('p') => {
                self.agent_mut().acp_controls_ui.picker = None;
                let _ = self.execute_slash_command("approval");
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(p) = &mut self.agent_mut().acp_controls_ui.picker {
                    p.selected = selected.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(p) = &mut self.agent_mut().acp_controls_ui.picker {
                    p.selected = (selected + 1).min(count.saturating_sub(1));
                }
            }
            _ => {}
        }
        true
    }

    pub(crate) fn handle_acp_controls_mouse(
        &mut self,
        kind: MouseEventKind,
        col: u16,
        row: u16,
    ) -> bool {
        if self.approval_panel_active
            || self.settings_panel_active
            || self.authoring_ui.requirement_picker_open
            || self.help_guide.active
            || self.agent_profile_panel_active
            || self.model_panel_active
            || self.session_panel_active
            || self.quit_pending_confirm
            || self.ai_interrupt_confirm
            || self.composer_editor.is_some()
            || self.history_search.is_some()
        {
            return false;
        }
        let open = self.agent().acp_controls_ui.picker.is_some();
        if matches!(kind, MouseEventKind::Down(MouseButton::Left)) {
            let target = self
                .agent()
                .acp_controls_ui
                .regions
                .iter()
                .rev()
                .find(|(rect, _)| rect.contains((col, row).into()))
                .map(|(_, target)| target.clone());
            if let Some(target) = target {
                self.activate_control(target);
                return true;
            }
        }
        if open && matches!(kind, MouseEventKind::ScrollDown | MouseEventKind::ScrollUp) {
            let key = if kind == MouseEventKind::ScrollDown {
                KeyCode::Down
            } else {
                KeyCode::Up
            };
            self.handle_acp_controls_key(KeyEvent::new(key, KeyModifiers::NONE));
        }
        open
    }
}

fn chip(frame: &mut Frame<'_>, area: Rect, label: String, target: Target, ui: &mut ControlsUi) {
    let is_agent = matches!(target, Target::Agent);
    let is_settings = matches!(target, Target::Settings);
    let is_auth = matches!(target, Target::Auth);
    let content = if let Some((name, value)) = label.split_once(": ") {
        let (val_text, has_chevron) = match value.strip_suffix(" ▾") {
            Some(v) => (v, true),
            None => (value, false),
        };
        let mut spans = vec![
            Span::styled(format!(" {name} "), Style::default().fg(theme::MUTED)),
            Span::styled(val_text.to_owned(), Style::default().fg(theme::FG)),
        ];
        if has_chevron {
            spans.push(Span::styled(" ▾ ", Style::default().fg(theme::MUTED)));
        } else {
            spans.push(Span::raw(" "));
        }
        Line::from(spans)
    } else if is_agent {
        let (name_text, has_chevron) = match label.strip_suffix(" ▾") {
            Some(v) => (v, true),
            None => (label.as_str(), false),
        };
        let padded = label.width().saturating_add(2) <= usize::from(area.width);
        let mut spans = Vec::new();
        if padded {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            name_text.to_owned(),
            Style::default()
                .fg(theme::PRIMARY)
                .add_modifier(ratatui::style::Modifier::BOLD),
        ));
        if has_chevron {
            spans.push(Span::styled(" ▾", Style::default().fg(theme::MUTED)));
        }
        if padded {
            spans.push(Span::raw(" "));
        }
        Line::from(spans)
    } else {
        let text = if label.width().saturating_add(2) <= usize::from(area.width) {
            format!(" {label} ")
        } else {
            label
        };
        let color = if is_auth {
            theme::WARNING
        } else if is_settings {
            theme::MUTED
        } else {
            theme::FG
        };
        Line::from(Span::styled(text, Style::default().fg(color)))
    };
    frame.render_widget(Paragraph::new(content), area);
    ui.regions.push((area, target));
}

/// Compact monochrome ACP settings affordance, pinned to the right edge of the
/// left composer content cluster (doc-8: agent name, option chips, then this).
pub(crate) const SETTINGS_ICON: &str = "⚙";

/// Draw every fitting control, retaining a settings entry for overflow.
pub(crate) fn render_bar(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    let Some(state) = app.agent().effective_acp_controls() else {
        return;
    };
    let agent = app
        .agent()
        .selected_acp_id
        .as_ref()
        .map(|id| {
            app.installed_acp_agents
                .iter()
                .find(|agent| &agent.id == id)
                .map(|agent| agent.name.clone())
                .unwrap_or_else(|| id.clone())
        })
        .unwrap_or_else(|| "ACP".into());
    let elapsed = app
        .agent()
        .acp_controls_ui
        .animation_started
        .map_or(std::time::Duration::ZERO, |start| start.elapsed());
    let status = if app.agent().mirrored_connecting {
        format!("{} Loading", loading_frame(elapsed))
    } else if state.pending {
        format!("{} Applying", loading_frame(elapsed))
    } else if state.auth_required {
        "Auth required".into()
    } else if state.error.is_some() || app.agent().acp_controls_ui.discovery_error.is_some() {
        "Error".into()
    } else if !state.ready && app.agent().acp_controls_ui.discovery_started {
        format!("{} Loading", loading_frame(elapsed))
    } else if state.ready {
        "Settings".into()
    } else {
        "Not connected".into()
    };
    let settings_as_icon = status == "Settings";
    let more = if settings_as_icon {
        String::new()
    } else if area.width < 32 {
        "⋯".into()
    } else if status.width().saturating_add(4) <= usize::from(area.width) {
        format!("{status} ▾")
    } else {
        status
    };
    // Doc-8: the settings affordance owns the right edge of the left content
    // cluster (left of the directory badge): the gear when connected, the
    // status chip (loading / auth / error / not-connected) otherwise. It stays
    // pinned there — clickable even when every option chip overflowed — and
    // never reclaims the directory badge's spot at the far right of the row.
    let (affordance_label, affordance_target, affordance_width) = if settings_as_icon {
        (
            SETTINGS_ICON.to_string(),
            Target::Settings,
            (SETTINGS_ICON.width() as u16).saturating_add(2),
        )
    } else {
        let width = (more.width() as u16 + 2).min(if area.width >= 8 {
            area.width / 2
        } else {
            area.width
        });
        let target = if state.auth_required && !state.auth_methods.is_empty() {
            Target::Auth
        } else {
            Target::Settings
        };
        (more, target, width)
    };
    let ui = &mut app.agent_mut().acp_controls_ui;
    ui.regions.clear();
    if area.height == 0 || area.width == 0 {
        return;
    }
    let affordance_width = affordance_width.min(area.width);
    chip(
        frame,
        Rect::new(
            area.right().saturating_sub(affordance_width),
            area.y,
            affordance_width,
            1,
        ),
        affordance_label,
        affordance_target,
        ui,
    );
    let mut x = area.x;
    let end = area
        .right()
        .saturating_sub(affordance_width.saturating_add(1));
    let mut controls = vec![(format!("{agent} ▾"), agent.clone(), Target::Agent)];
    controls.extend(state.config.options.iter().map(|o| {
        let val = o.value_label().to_string();
        (
            format!("{}: {} ▾", o.name, val),
            val,
            Target::Option(o.id.clone()),
        )
    }));
    let mut rendered_any = false;
    for (mut label, short_val, target) in controls {
        let sep_width = u16::from(rendered_any);
        let mut width = label.width().saturating_add(2).min(u16::MAX as usize) as u16;
        if x.saturating_add(sep_width + width) > end {
            let available = end.saturating_sub(x.saturating_add(sep_width));
            if matches!(&target, Target::Agent) {
                if available >= 3 {
                    let budget = available.saturating_sub(3) as usize;
                    let mut used = 0;
                    label = agent
                        .chars()
                        .take_while(|ch| {
                            used += ch.width().unwrap_or(0);
                            used <= budget
                        })
                        .collect();
                    label.push('▾');
                    width = available;
                }
            } else if available >= 6 {
                // On narrow screens, try a compact value-only chip (`value ▾`)
                // before overflowing the option into the `⚙` settings picker.
                let compact = format!("{short_val} ▾");
                let compact_w = compact.width().saturating_add(2).min(u16::MAX as usize) as u16;
                if compact_w <= available {
                    label = compact;
                    width = compact_w;
                } else {
                    let budget = available.saturating_sub(4) as usize;
                    let mut used = 0;
                    label = short_val
                        .chars()
                        .take_while(|ch| {
                            used += ch.width().unwrap_or(0);
                            used <= budget
                        })
                        .collect();
                    label.push_str("…▾");
                    width = (label.width().saturating_add(2) as u16).min(available);
                }
            }
        }
        if x.saturating_add(sep_width + width) > end {
            continue;
        }
        if rendered_any {
            frame.render_widget(
                Paragraph::new("·").style(Style::default().fg(theme::BORDER)),
                Rect::new(x, area.y, 1, 1),
            );
            x = x.saturating_add(1);
        }
        chip(frame, Rect::new(x, area.y, width, 1), label, target, ui);
        x = x.saturating_add(width);
        rendered_any = true;
    }
    if let Some((x, y)) = app.mouse_position {
        for (rect, _) in &app.agent().acp_controls_ui.regions {
            if rect.contains((x, y).into()) {
                frame
                    .buffer_mut()
                    .set_style(*rect, Style::default().bg(theme::HOVER_BG));
                break;
            }
        }
    }
}

/// Whether `TESHI_ACP_PERMISSION_POLICY=auto` forces ACP sessions to `Auto`.
///
/// Cached once in production so per-frame UI rendering never hits `std::env::var`.
pub(crate) fn acp_policy_env_forced_auto() -> bool {
    #[cfg(test)]
    {
        std::env::var("TESHI_ACP_PERMISSION_POLICY").as_deref() == Ok("auto")
    }
    #[cfg(not(test))]
    {
        static FORCED_AUTO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *FORCED_AUTO
            .get_or_init(|| std::env::var("TESHI_ACP_PERMISSION_POLICY").as_deref() == Ok("auto"))
    }
}

/// Read an agent's remembered approval mode; a missing file means none is saved.
pub(crate) fn read_approval_preference(
    path: &std::path::Path,
) -> anyhow::Result<Option<teshi_agent::approval::ApprovalMode>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn loading_frame(elapsed: std::time::Duration) -> &'static str {
    const FRAMES: [&str; 4] = ["◐", "◓", "◑", "◒"];
    FRAMES[(elapsed.as_millis() / 120 % FRAMES.len() as u128) as usize]
}

/// Render the settings picker above all underlying controls.
pub(crate) fn render_picker(frame: &mut Frame<'_>, app: &mut App) {
    let Some(picker) = app.agent().acp_controls_ui.picker.clone() else {
        return;
    };
    let Some(state) = app.agent().effective_acp_controls() else {
        return;
    };
    let screen = frame.area();
    let count = picker.option.as_ref().map_or_else(
        || {
            if matches!(picker.scope, PickerScope::Auth) {
                state.auth_methods.len()
            } else {
                picker.scope.options(&state.config).len()
            }
        },
        |o| o.choices.len(),
    );
    let width = screen.width.min(60);
    let height = screen.height.min((count.saturating_add(6).min(20)) as u16);
    if width < 4 || height < 5 {
        return;
    }
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.bottom().saturating_sub(height + 3).max(screen.y),
        width,
        height,
    );
    let title = match (&picker.scope, &picker.option) {
        (PickerScope::Auth, _) => "ACP authentication".into(),
        (PickerScope::Approvals, Some(o)) => format!("ACP approvals: {}", o.name),
        (PickerScope::Approvals, None) => "ACP approvals".into(),
        (PickerScope::Settings, Some(o)) => o.name.clone(),
        (PickerScope::Settings, None) => "ACP settings".into(),
    };
    let block = theme::popup_block(format!(" {title} "));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    let rows: Vec<String> = if matches!(picker.scope, PickerScope::Auth) {
        state.auth_methods.iter().map(|m| m.name.clone()).collect()
    } else if let Some(option) = &picker.option {
        option
            .choices
            .iter()
            .map(|c| {
                format!(
                    "{} {}{}",
                    if c.value == option.current {
                        "●"
                    } else {
                        "○"
                    },
                    c.group
                        .as_ref()
                        .map(|g| format!("{g} / "))
                        .unwrap_or_default(),
                    c.name
                )
            })
            .collect()
    } else {
        picker
            .scope
            .options(&state.config)
            .into_iter()
            .map(|o| {
                format!(
                    "{}: {}{}",
                    o.name,
                    o.value_label(),
                    if o.choices.is_empty() {
                        " (unsupported type)"
                    } else {
                        ""
                    }
                )
            })
            .collect()
    };
    let selected = picker.selected.min(rows.len().saturating_sub(1));
    let visible = inner.height.saturating_sub(4) as usize;
    let start = selected.saturating_sub(visible.saturating_sub(1));
    let ui = &mut app.agent_mut().acp_controls_ui;
    ui.regions.clear();
    for (offset, (index, text)) in rows
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let rect = Rect::new(inner.x, inner.y + offset as u16, inner.width, 1);
        let style = if index == selected {
            theme::selected_row(true)
        } else {
            Style::default().fg(theme::FG)
        };
        frame.render_widget(Paragraph::new(text.clone()).style(style), rect);
        ui.regions.push((rect, Target::Row(index)));
    }
    let description = if matches!(picker.scope, PickerScope::Auth) {
        state
            .auth_methods
            .get(selected)
            .and_then(|m| m.description.as_deref())
    } else {
        picker.option.as_ref().and_then(|o| {
            o.choices
                .get(selected)
                .and_then(|c| c.description.as_deref())
                .or(o.description.as_deref())
        })
    };
    let elapsed = ui
        .animation_started
        .map_or(std::time::Duration::ZERO, |start| start.elapsed());
    let fallback = if state.pending {
        format!("{} Applying setting...", loading_frame(elapsed))
    } else if !state.ready && !state.auth_required {
        format!("{} Loading agent settings...", loading_frame(elapsed))
    } else if rows.is_empty() {
        if picker.option.is_some() {
            "This agent setting uses an unsupported type".into()
        } else if matches!(picker.scope, PickerScope::Auth) {
            "This ACP agent did not advertise authentication methods".into()
        } else if matches!(picker.scope, PickerScope::Approvals) {
            "This ACP agent does not advertise approval settings or modes".into()
        } else {
            "No editable settings advertised by this agent".into()
        }
    } else if matches!(picker.scope, PickerScope::Auth) {
        "↑/↓ select · Enter authenticate · Esc close".into()
    } else {
        "↑/↓ select · Enter apply · ← settings · Esc close".into()
    };
    let message = if matches!(picker.scope, PickerScope::Auth) {
        picker
            .error
            .as_deref()
            .or(description)
            .or(ui.discovery_error.as_deref())
            .unwrap_or(&fallback)
    } else {
        picker
            .error
            .as_deref()
            .or(state.error.as_deref())
            .or(ui.discovery_error.as_deref())
            .or(description)
            .unwrap_or(&fallback)
    };
    frame.render_widget(
        Paragraph::new(message)
            .style(Style::default().fg(theme::FG))
            .wrap(ratatui::widgets::Wrap { trim: true }),
        Rect::new(inner.x, inner.bottom().saturating_sub(3), inner.width, 2),
    );
    let footer = Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1);
    let (footer_text, buttons) = if matches!(picker.scope, PickerScope::Auth) {
        (
            "[Close]  [Agent]",
            [(0, 7, Target::Close), (9, 7, Target::Agent)],
        )
    } else {
        (
            "[Back]  [Agent]",
            [(0, 6, Target::Back), (8, 7, Target::Agent)],
        )
    };
    frame.render_widget(Paragraph::new(Line::from(footer_text)), footer);
    for (offset, width, target) in buttons {
        if offset + width <= inner.width {
            ui.regions
                .push((Rect::new(inner.x + offset, footer.y, width, 1), target));
        }
    }
}
