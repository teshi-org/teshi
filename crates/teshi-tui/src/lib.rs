mod acp_agents;
mod acp_controls;
mod agent;
mod agent_selection;
mod ai_context;
mod app;
mod auth;
mod authoring_tab;
mod bdd_nav;
mod chat_images;
mod chat_pastes;
mod chat_state;
mod chat_title;
mod cli;
mod command_palette;
mod composer;
mod config;
mod daemon_bridge;
mod diff;
mod dir_picker;
mod doc_images;
mod editor_buffer;
mod engine;
mod feature_browser;
mod feature_discovery;
pub(crate) mod feature_tags;
mod generation_state;
mod highlight;
mod i18n;
mod image_view;
mod input;
mod keymap;
mod lazy_features;
mod llm;
pub mod markdown;
mod mindmap;
mod osc52;
#[cfg(feature = "bench")]
#[doc(hidden)]
pub mod perf_bench;
mod profiles;
mod project_context;
mod prompt_history;
mod runner;

pub use runner::{RUN_BLOCKED_EXIT_CODE, RunBlocked};
mod json_highlight;
mod run_history;
mod run_inspector;
mod run_timeline;
mod session;
mod terminal_notify;
mod terminal_title;
mod test_frame;
mod test_points_tab;
mod theme;
mod ui;
mod version;
mod web_review;
mod workspace_panel;

pub use app::{RequirementsTabSnapshot, requirements_tab_without_project};
pub use cli::agent::launch_agent_web;
pub use version::{VersionInfo, version_display, version_info};

use std::fmt;
use std::io;
use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::Command;
use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

/// Enable mouse tracking for in-app selection (click, drag, scroll) using
/// ANSI escape sequences — basic tracking (`?1000h`) for click/release,
/// button-event tracking (`?1002h`) for drag in terminals that do not implement
/// `?1003h` (such as Termux), any-event tracking (`?1003h`) for drag and hover
/// detection, RXVT extended coordinates (`?1015h`) as a compatibility fallback,
/// and SGR extended coordinates (`?1006h`) as the preferred encoding.
///
/// Send this only after the Windows console takes VT input
/// ([`input::EventSource::new`]); until then conhost owns mouse tracking and
/// swallows these modes instead of forwarding them, so a terminal behind a
/// ConPTY (an SSH session, for example) never starts reporting touches.
struct EnableAppMouseCapture;

impl Command for EnableAppMouseCapture {
    fn write_ansi(&self, f: &mut impl fmt::Write) -> fmt::Result {
        f.write_str("\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h")
    }

    #[cfg(windows)]
    fn execute_winapi(&self) -> io::Result<()> {
        Ok(())
    }

    #[cfg(windows)]
    fn is_ansi_code_supported(&self) -> bool {
        // Mouse tracking is an output protocol between teshi and the terminal
        // (or multiplexer). Force the ANSI path even when crossterm cannot
        // detect VT support through a Zellij pseudoterminal.
        true
    }
}

/// Disable mouse tracking that was enabled by [`EnableAppMouseCapture`].
struct DisableAppMouseCapture;

impl Command for DisableAppMouseCapture {
    fn write_ansi(&self, f: &mut impl fmt::Write) -> fmt::Result {
        f.write_str("\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l")
    }

    #[cfg(windows)]
    fn execute_winapi(&self) -> io::Result<()> {
        Ok(())
    }

    #[cfg(windows)]
    fn is_ansi_code_supported(&self) -> bool {
        true
    }
}

use app::App;
use keymap::{Action, KeyContext};

struct TerminalGuard {
    raw_mode: bool,
    alt_screen: bool,
    cursor_hidden: bool,
    mouse_capture: bool,
}

impl TerminalGuard {
    fn setup() -> Result<Self> {
        let no_raw = std::env::var_os("TESHI_NO_RAW").is_some();
        let no_alt = std::env::var_os("TESHI_NO_ALT").is_some();
        let mut guard = Self {
            raw_mode: false,
            alt_screen: false,
            cursor_hidden: false,
            mouse_capture: false,
        };
        if !no_raw {
            enable_raw_mode()?;
            guard.raw_mode = true;
        }
        if !no_alt {
            execute!(io::stdout(), EnterAlternateScreen)?;
            guard.alt_screen = true;
        }
        execute!(io::stdout(), Hide)?;
        guard.cursor_hidden = true;
        execute!(io::stdout(), EnableBracketedPaste)?;
        Ok(guard)
    }

    /// Ask the terminal to report pointer events (click, drag, wheel, touch).
    ///
    /// Call this after [`input::EventSource::new`] so the Windows console
    /// already reads input as VT. ConPTY otherwise answers the request itself
    /// and forwards only a folded `?1003;1006h`, which leaves terminals that
    /// honour the plain modes (a phone's touchscreen over SSH, for instance)
    /// with no pointer input at all.
    fn enable_mouse_capture(&mut self) -> Result<()> {
        execute!(io::stdout(), EnableAppMouseCapture)?;
        self.mouse_capture = true;
        Ok(())
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if self.mouse_capture {
            let _ = execute!(io::stdout(), DisableAppMouseCapture);
            let _ = execute!(io::stdout(), DisableBracketedPaste);
        }
        if self.cursor_hidden {
            let _ = execute!(io::stdout(), Show);
        }
        if self.raw_mode {
            let _ = disable_raw_mode();
        }
        if self.alt_screen {
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
        }
    }
}

fn write_diagnostic_event(writer: &mut impl Write, event: &Event) -> io::Result<()> {
    match event {
        Event::Key(key_event) if matches!(key_event.code, KeyCode::Char(_)) => writeln!(
            writer,
            "event: Key {{ code: Char(<redacted>), modifiers: {:?}, kind: {:?}, state: {:?} }}",
            key_event.modifiers, key_event.kind, key_event.state
        ),
        Event::Paste(_) => writeln!(writer, "event: Paste(<redacted>)"),
        _ => writeln!(writer, "event: {event:?}"),
    }
}

/// Runs the terminal application and non-interactive CLI commands.
pub fn run() -> Result<()> {
    let mut diag_file = std::env::var("TESHI_DIAG_PATH").ok().and_then(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    if let Some(file) = diag_file.as_mut() {
        let _ = writeln!(
            file,
            "pid {}: teshi {} entered main",
            std::process::id(),
            version_display()
        );
    }

    let cli_args = cli::parse_cli();
    let requirements_root = cli_args.requirements_root.clone();

    match cli_args.command {
        Some(cli::Command::Update {
            status,
            retry_install,
            force_close,
            check,
            channel,
            yes,
            json,
        }) => {
            return cli::update::handle_update(
                status,
                check,
                retry_install,
                force_close,
                channel.as_deref(),
                yes,
                json,
            );
        }
        Some(cli::Command::Check(args)) => {
            return cli::check::handle_check_command(&args);
        }
        Some(cli::Command::Auth { action }) => {
            return cli::auth::handle_auth_command(&action);
        }
        Some(cli::Command::Acp { action }) => {
            return cli::acp::handle_acp_command(&action);
        }
        Some(cli::Command::Agent { action }) => return cli::agent::run(action),
        Some(cli::Command::Desktop {
            project,
            path,
            start_embedded,
        }) => {
            return cli::desktop::spawn_desktop(
                project.as_deref(),
                path.as_deref(),
                start_embedded,
                requirements_root.as_deref(),
            );
        }
        Some(cli::Command::Requirements { action }) => {
            return cli::requirements::handle_requirements_command(
                &action,
                requirements_root.as_deref(),
            );
        }
        Some(cli::Command::Testpoints { action }) => {
            return cli::testpoints::handle_testpoints_command(
                &action,
                requirements_root.as_deref(),
            );
        }
        Some(cli::Command::Workspace { action }) => {
            return cli::workspace::handle_workspace_command(&action);
        }
        Some(cli::Command::Approval { action }) => {
            return cli::approval::handle_approval_command(&action);
        }
        Some(cli::Command::Tui {
            path,
            scenario,
            runner_cmd,
        }) => {
            return runner::run_tui(std::path::Path::new(&path), scenario.as_deref(), runner_cmd);
        }
        Some(cli::Command::Run {
            path,
            scenario,
            runner_cmd,
            runner_arg,
            runner_cwd,
            report,
            explain,
            json,
            progress,
            strict,
            feature,
        }) => {
            let mut opts = cli::Command::run_options(
                path, scenario, runner_cmd, runner_arg, runner_cwd, report, feature,
            );
            opts.explain = explain;
            opts.json = json;
            opts.progress = progress;
            opts.strict = strict;
            return runner::run_with_options(opts);
        }
        Some(cli::Command::Steps { action }) => {
            return cli::steps::handle_steps_command(&action);
        }
        Some(cli::Command::Browser { action }) => {
            return cli::browser::handle_browser_command(&action);
        }
        Some(cli::Command::Mcp { action }) => {
            return cli::mcp::handle_mcp_command(&action);
        }
        Some(cli::Command::InstallSkill { dry_run, yes }) => {
            return cli::install_skill::handle_install_skill(dry_run, yes);
        }
        Some(cli::Command::Diagnostics {
            action: cli::DiagnosticsCommand::Show { id, json },
        }) => {
            let id = teshi_core::diagnostics::Id::try_from(id).map_err(anyhow::Error::msg)?;
            let events = teshi_core::diagnostics::show(id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&events)?);
            } else if events.is_empty() {
                println!("No retained diagnostic events for {id}");
            } else {
                for event in events {
                    println!("{event}");
                }
            }
            return Ok(());
        }
        Some(cli::Command::Trace { action }) => {
            return cli::trace::handle_trace_command(&action);
        }
        Some(cli::Command::WinApp { action }) => {
            return cli::winapp::handle_winapp_command(&action);
        }
        Some(cli::Command::Api { action }) => {
            return cli::api::handle_api_command(&action);
        }
        Some(cli::Command::Terminal { action }) => {
            return cli::terminal::handle_terminal_command(&action);
        }
        Some(cli::Command::Export { args }) => {
            return cli::export::handle_export_command(&args);
        }
        Some(cli::Command::Daemon { project, action }) => {
            return cli::daemon::handle_daemon_command(project.as_deref(), &action);
        }
        Some(cli::Command::Record {
            url,
            feature,
            auto_propose,
        }) => {
            return engine::handle_record_command(&url, feature.as_deref(), auto_propose);
        }
        Some(cli::Command::Generate { action }) => {
            return engine::handle_generate_command(&action);
        }
        None => {}
    }

    let use_daemon = !cli_args.standalone
        && !teshi_agent_daemon::is_standalone_env()
        && std::env::var_os("TESHI_TUI_RUNNER").is_none();
    // Probe the daemon before taking over the terminal so a live incompatible or
    // stuck daemon can refuse startup with a readable `teshi daemon restart` hint
    // instead of silently writing `sessions/*.json` from a second process.
    let mut daemon_connect = None;
    let mut standalone_fallback = None;
    if use_daemon {
        match teshi_agent_daemon::agent_daemon_dir() {
            Ok(dir) => match teshi_agent_daemon::ensure_agent_daemon(&dir) {
                Ok(connected) => daemon_connect = Some((dir, connected)),
                Err(error) if teshi_agent_daemon::daemon_process_alive(&dir) => {
                    return Err(error.context(
                        "a live agent daemon is already running; run `teshi daemon restart`",
                    ));
                }
                Err(error) => {
                    standalone_fallback =
                        Some(standalone_diagnostic(&error, "daemon_start_failed"));
                }
            },
            Err(error) => {
                standalone_fallback =
                    Some(standalone_diagnostic(&error, "daemon_directory_failed"));
            }
        }
    }

    let mut guard = TerminalGuard::setup()?;
    // Query the terminal before anything reads stdin: the graphics probe
    // consumes the terminal's reply, and `EventSource` starts a reader on
    // Windows that would take those bytes instead.
    let image_detection = image_view::init();
    if let Some(file) = diag_file.as_mut() {
        let _ = writeln!(
            file,
            "image protocol: {} ({})",
            image_detection.support.label(),
            image_detection.detail
        );
        let _ = file.flush();
    }
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    let mut app = App::load_cli_project(&cli_args)?;
    app.set_image_support(image_detection);
    app.version = version_display().to_string();
    app.load_inject_prompt_sections();
    if let Some((dir, connected)) = daemon_connect {
        let build_differs = connected.build_differs();
        let options = teshi_agent_daemon::ClientConnectOptions {
            handles_terminal_notifications: terminal_notify::notifications_enabled(),
        };
        match teshi_agent_daemon::DaemonClient::connect_with_options(
            connected.manifest,
            Some(dir.clone()),
            Some(app.project.root_dir.clone()),
            options,
        ) {
            Ok(client) => app.attach_daemon_client(client, build_differs),
            Err(error) if teshi_agent_daemon::daemon_process_alive(&dir) => {
                return Err(error.context(
                    "a live agent daemon is already running; run `teshi daemon restart`",
                ));
            }
            Err(error) => {
                standalone_fallback = Some(standalone_diagnostic(&error, "daemon_connect_failed"));
            }
        }
    }
    app.restore_startup_sidebar();
    if let Some((operation_id, message)) = standalone_fallback {
        app.standalone_fallback_operation = Some(operation_id);
        app.status = message.clone();
        app.set_status_message(message);
    }
    let mut event_source = input::EventSource::new()?;
    // Pointer reporting goes out only once the console reads input as VT;
    // see `TerminalGuard::enable_mouse_capture`.
    guard.enable_mouse_capture()?;
    let mut terminal_title = terminal_title::TerminalTitle::new();
    let test_frame_path = std::env::var_os("TESHI_TEST_FRAME_PATH").map(std::path::PathBuf::from);
    // A pending installation update asks console processes to exit through an
    // installation-scoped marker; source builds resolve no root and never watch.
    let mut update_exit = teshi_update::install::Installation::detect(
        &std::env::current_exe()?,
        &teshi_core::version::build_identity(),
    )
    .ok()
    .and_then(|installation| installation.root)
    .map(|root| teshi_update::processes::ExitRequestWatcher::new(&root));

    // Match the active-animation 50ms poll cadence so 100-120ms spinners tick
    // without beating/aliasing against the redraw interval.
    const ANIMATION_INTERVAL: Duration = Duration::from_millis(50);
    const HOVER_THROTTLE: Duration = Duration::from_millis(33);

    let mut needs_redraw = true;
    let mut hover_dirty = false;
    let mut last_draw = Instant::now();
    let mut last_animation_draw = Instant::now();
    let mut last_terminal_size = terminal.size().ok();

    while !app.should_quit {
        let mut polled_change = false;
        polled_change |= app.poll_runner_events();
        polled_change |= app.expire_inspector();
        polled_change |= app.poll_acp_registry();
        polled_change |= app.poll_llm_events();
        if let Err(error) = app.save_sessions(false) {
            app.status = format!("Failed to save conversations: {error}");
            app.set_status_message(app.status.clone());
            polled_change = true;
        }
        polled_change |= app.poll_lazy_features();
        polled_change |= app.poll_history_index();
        polled_change |= app.poll_requirement_link_scan();
        polled_change |= app.poll_git_status();
        polled_change |= app.poll_feature_browser_search();
        polled_change |= app.poll_requirement_search();
        polled_change |= app.poll_external_feature_changes();
        polled_change |= app.poll_external_requirement_changes();
        polled_change |= app.poll_buffer_diagnostics();
        polled_change |= app.poll_workspace_init();
        polled_change |= app.poll_status_message_expiry();
        if let Some(watcher) = update_exit.as_mut()
            && watcher.poll().is_some()
        {
            app.request_update_exit();
            polled_change = true;
        }
        polled_change |= app.screenshot.poll();
        polled_change |= app.inline_images.poll();
        polled_change |= app.poll_web_review();

        if polled_change {
            needs_redraw = true;
            // Prioritize ready user input over background daemon/runner bursts:
            // drain any queued keystrokes/scrolls right before drawing so input
            // is never starved and paints in the very same frame.
            drain_terminal_events(
                &mut app,
                &mut event_source,
                Duration::ZERO,
                diag_file.as_mut(),
                &mut needs_redraw,
                &mut hover_dirty,
            )?;
            if app.should_quit {
                break;
            }
        }
        #[cfg(target_os = "linux")]
        event_source.sync_input_method(&app);

        // Windows ConPTY VT input (ReadConsoleW) does not emit resize escape
        // sequences on buffer resize, so skipping idle redraws would miss a
        // window resize until the next input event unless we check terminal size.
        #[cfg(windows)]
        if let Ok(current_size) = terminal.size()
            && last_terminal_size != Some(current_size)
        {
            last_terminal_size = Some(current_size);
            needs_redraw = true;
        }
        #[cfg(not(windows))]
        let _ = &mut last_terminal_size;
        let streaming_tiles =
            app.screenshot.has_pending_tiles() || app.inline_images.has_pending_tiles();
        if streaming_tiles {
            needs_redraw = true;
        }
        let active_animation = app.has_active_animation();
        let now = Instant::now();
        if active_animation && now.duration_since(last_animation_draw) >= ANIMATION_INTERVAL {
            needs_redraw = true;
        }
        if hover_dirty && now.duration_since(last_draw) >= HOVER_THROTTLE {
            needs_redraw = true;
        }
        if app
            .age_deadline
            .get()
            .is_some_and(|deadline| now >= deadline)
            || ui::chat::transcript_date_changed(&app)
        {
            needs_redraw = true;
        }

        if needs_redraw || polled_change || active_animation {
            terminal_title.sync(&app);
        }
        if needs_redraw {
            if app.screenshot.prepare_frame(&mut terminal)? {
                app.inline_images.forget_painted();
            }
            app.inline_images.begin_frame();
            let inline_plan = {
                let completed = terminal.draw(|frame| ui::render(frame, &mut app))?;
                if let Some(path) = &test_frame_path
                    && !app.inspector_private()
                {
                    // A text fragment can precede the final layout in a PTY reader.
                    // Publish only after draw/flush completed and hit regions exist.
                    test_frame::publish(path, &completed)?;
                }
                app.inline_images.has_work().then(|| {
                    app.inline_images
                        .plan_frame(completed.buffer, app.screenshot.visible)
                })
            };
            if let Some(plan) = inline_plan
                && plan.has_work()
            {
                // Inline repairs go first so the screenshot overlay's pixels end on top.
                app.inline_images
                    .flush_frame(terminal.backend_mut(), plan)?;
            }
            app.screenshot.finish_frame(&mut terminal)?;
            let drawn_at = Instant::now();
            last_draw = drawn_at;
            if active_animation {
                last_animation_draw = drawn_at;
            }
            needs_redraw = false;
            hover_dirty = false;
        }

        // Drain bounded input bursts before redrawing the complete chat. A
        // redraw per character makes pasted prompts stall as history grows.
        // Only active pixel-tile flushing needs 4ms pacing; background decodes
        // and idle states avoid spinning the UI loop.
        let streaming_tiles =
            app.screenshot.has_pending_tiles() || app.inline_images.has_pending_tiles();
        let first_wait = compute_event_wait(
            &app,
            streaming_tiles,
            hover_dirty,
            active_animation,
            last_draw,
            HOVER_THROTTLE,
        );
        drain_terminal_events(
            &mut app,
            &mut event_source,
            first_wait,
            diag_file.as_mut(),
            &mut needs_redraw,
            &mut hover_dirty,
        )?;
    }

    // Leave the alternate screen before any teardown work. Saving sessions and
    // reaping agent processes can block for seconds; the shell must come back
    // at once, with that work visible in the normal terminal instead of behind
    // a frozen full-screen UI.
    drop(terminal_title);
    drop(terminal);
    // Stop the Windows VT reader and restore its saved console mode before
    // `TerminalGuard` leaves raw mode; dropping `guard` first lets
    // `ConsoleModeGuard` overwrite cooked mode back to crossterm's raw mode.
    // Linux restores the input method while the alternate screen still owns focus.
    #[cfg(any(windows, target_os = "linux"))]
    drop(event_source);
    drop(guard);

    if app.is_daemon_mode() {
        // Detach cleanly from the persistent user-level daemon without stopping
        // background ACP/Native sessions or racing daemon disk persistence.
        drop(app);
        return Ok(());
    }

    let saved = app.save_sessions(true);
    stop_agents(&mut app);
    drop(app);
    saved?;
    Ok(())
}

/// Source of terminal input events used by the production TUI loop and headless tests.
pub(crate) trait TerminalEventSource {
    fn next_event(&mut self, timeout: Duration) -> Result<Option<Event>>;
}

impl TerminalEventSource for input::EventSource {
    fn next_event(&mut self, timeout: Duration) -> Result<Option<Event>> {
        self.next(timeout)
    }
}
fn single_line_paste(text: &str) -> String {
    text.lines()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .map(|c| if matches!(c, '\t' | '\r') { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect()
}

/// Computes the next blocking wait duration before polling background sources.
///
/// Demand-driven pacing avoids spinning the UI loop when idle while keeping
/// keyboard/mouse wakeups instantaneous (`event::poll` returns immediately on
/// input regardless of timeout).
pub(crate) fn compute_event_wait(
    app: &App,
    streaming_tiles: bool,
    hover_dirty: bool,
    active_animation: bool,
    last_draw: Instant,
    hover_throttle: Duration,
) -> Duration {
    if streaming_tiles {
        Duration::from_millis(4)
    } else if app.agent_has_backlog || app.runner_has_backlog {
        Duration::ZERO
    } else if hover_dirty {
        hover_throttle
            .saturating_sub(last_draw.elapsed())
            .max(Duration::from_millis(1))
    } else if active_animation || app.has_pending_timers() {
        Duration::from_millis(50)
    } else if app.is_daemon_mode() {
        Duration::from_millis(250)
    } else {
        Duration::from_millis(500)
    }
}

/// Drains a bounded burst of terminal events, coalescing high-frequency
/// pointer moves, drags, resizes, and identical wheel scrolls while never
/// dropping keystrokes or forcing redraws on `KeyEventKind::Release`.
pub(crate) fn drain_terminal_events(
    app: &mut App,
    event_source: &mut impl TerminalEventSource,
    first_wait: Duration,
    mut diag_file: Option<&mut std::fs::File>,
    needs_redraw: &mut bool,
    hover_dirty: &mut bool,
) -> Result<()> {
    let mut pending_mouse_move: Option<(u16, u16, KeyModifiers)> = None;
    let mut pending_mouse_drag: Option<(crossterm::event::MouseButton, u16, u16, KeyModifiers)> =
        None;
    let mut pending_scroll: Option<(MouseEventKind, u16, u16, KeyModifiers, usize)> = None;
    let mut pending_resize: Option<(u16, u16)> = None;

    let flush_coalesced =
        |app: &mut App,
         needs_redraw: &mut bool,
         pending_move: &mut Option<(u16, u16, KeyModifiers)>,
         pending_drag: &mut Option<(crossterm::event::MouseButton, u16, u16, KeyModifiers)>,
         pending_scroll: &mut Option<(MouseEventKind, u16, u16, KeyModifiers, usize)>|
         -> Result<()> {
            if let Some((col, row, modifiers)) = pending_move.take() {
                let before = app.hover_visual_fingerprint();
                app.handle_mouse_event(MouseEventKind::Moved, col, row, modifiers)?;
                *needs_redraw |= app.hover_visual_fingerprint() != before;
            }
            if let Some((btn, col, row, modifiers)) = pending_drag.take() {
                app.handle_mouse_event(MouseEventKind::Drag(btn), col, row, modifiers)?;
                *needs_redraw = true;
            }
            if let Some((kind, col, row, modifiers, count)) = pending_scroll.take() {
                *needs_redraw |= app.handle_mouse_scroll_burst(kind, col, row, modifiers, count)?;
            }
            Ok(())
        };

    for event_index in 0..256 {
        let timeout = if event_index == 0 {
            first_wait
        } else {
            Duration::ZERO
        };
        let Some(terminal_event) = event_source.next_event(timeout)? else {
            break;
        };
        if app.inspector_event(&terminal_event) {
            *needs_redraw = true;
            continue;
        }
        if let Some(file) = diag_file.as_deref_mut() {
            let _ = write_diagnostic_event(file, &terminal_event);
            let _ = file.flush();
        }
        // Coalesce bursty non-destructive events before mutating app state.
        match &terminal_event {
            Event::Mouse(mouse_event) if matches!(mouse_event.kind, MouseEventKind::Moved) => {
                if pending_mouse_drag.is_some() || pending_scroll.is_some() {
                    flush_coalesced(
                        app,
                        needs_redraw,
                        &mut pending_mouse_move,
                        &mut pending_mouse_drag,
                        &mut pending_scroll,
                    )?;
                }
                pending_mouse_move =
                    Some((mouse_event.column, mouse_event.row, mouse_event.modifiers));
                continue;
            }
            Event::Mouse(mouse_event) => {
                if let MouseEventKind::Drag(btn) = mouse_event.kind {
                    if pending_mouse_move.is_some() || pending_scroll.is_some() {
                        flush_coalesced(
                            app,
                            needs_redraw,
                            &mut pending_mouse_move,
                            &mut pending_mouse_drag,
                            &mut pending_scroll,
                        )?;
                    }
                    if let Some((prev_btn, _, _, prev_mod)) = pending_mouse_drag
                        && (prev_btn != btn || prev_mod != mouse_event.modifiers)
                    {
                        flush_coalesced(
                            app,
                            needs_redraw,
                            &mut pending_mouse_move,
                            &mut pending_mouse_drag,
                            &mut pending_scroll,
                        )?;
                    }
                    pending_mouse_drag = Some((
                        btn,
                        mouse_event.column,
                        mouse_event.row,
                        mouse_event.modifiers,
                    ));
                    continue;
                }
                if matches!(
                    mouse_event.kind,
                    MouseEventKind::ScrollUp
                        | MouseEventKind::ScrollDown
                        | MouseEventKind::ScrollLeft
                        | MouseEventKind::ScrollRight
                ) {
                    if pending_mouse_move.is_some() || pending_mouse_drag.is_some() {
                        flush_coalesced(
                            app,
                            needs_redraw,
                            &mut pending_mouse_move,
                            &mut pending_mouse_drag,
                            &mut pending_scroll,
                        )?;
                    }
                    if let Some((kind, col, row, modifiers, count)) = pending_scroll.as_mut()
                        && *kind == mouse_event.kind
                        && *col == mouse_event.column
                        && *row == mouse_event.row
                        && *modifiers == mouse_event.modifiers
                    {
                        *count = count.saturating_add(1);
                        continue;
                    }
                    flush_coalesced(
                        app,
                        needs_redraw,
                        &mut pending_mouse_move,
                        &mut pending_mouse_drag,
                        &mut pending_scroll,
                    )?;
                    pending_scroll = Some((
                        mouse_event.kind,
                        mouse_event.column,
                        mouse_event.row,
                        mouse_event.modifiers,
                        1,
                    ));
                    continue;
                }
            }
            Event::Resize(w, h) => {
                pending_resize = Some((*w, *h));
                continue;
            }
            Event::FocusGained | Event::FocusLost => {
                // Focus notifications do not alter rendered TUI state.
                continue;
            }
            Event::Key(key_event)
                if !matches!(key_event.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
            {
                // Ignore key-release events before marking the frame dirty.
                continue;
            }
            _ => {}
        }

        flush_coalesced(
            app,
            needs_redraw,
            &mut pending_mouse_move,
            &mut pending_mouse_drag,
            &mut pending_scroll,
        )?;
        *needs_redraw = true;
        match terminal_event {
            Event::Key(key_event) => {
                // Ctrl+C copies an active selection; otherwise every Esc path
                // (panels, searches, overlays, mode ladder) must stay reachable
                // on tablets whose Escape key is unreliable.
                let key_event = if key_event.code == KeyCode::Char('c')
                    && key_event.modifiers == KeyModifiers::CONTROL
                {
                    if app.has_copyable_selection() {
                        app.handle_action(Action::CopySelection)?;
                        continue;
                    }
                    KeyEvent {
                        code: KeyCode::Esc,
                        modifiers: KeyModifiers::NONE,
                        kind: key_event.kind,
                        state: key_event.state,
                    }
                } else {
                    key_event
                };
                if app.handle_action_overflow_key(key_event)? {
                    continue;
                }
                if app.handle_settings_panel_key(key_event) {
                    continue;
                }
                if app.handle_help_guide_key(key_event) {
                    continue;
                }
                if app.handle_command_palette_key(key_event)? {
                    continue;
                }
                if app.handle_requirement_picker_key(key_event) {
                    continue;
                }
                if app.handle_acp_controls_key(key_event) {
                    continue;
                }
                if app.handle_screenshot_key(key_event) {
                    continue;
                }
                if app.handle_run_menu_key(key_event) {
                    continue;
                }
                // The project picker reserves j/k for recent-entry
                // navigation. In the Open path field they are ordinary
                // path characters, so route them directly before the
                // shared picker keymap consumes them as movement.
                if app.project_switch.path_input().is_some()
                    && matches!(
                        (key_event.code, key_event.modifiers),
                        (
                            KeyCode::Char('j' | 'k' | 'J' | 'K'),
                            KeyModifiers::NONE | KeyModifiers::SHIFT
                        )
                    )
                {
                    if let KeyCode::Char(ch) = key_event.code {
                        app.project_switch.append_path_input(ch);
                    }
                    continue;
                }
                // Rename / create / add-directory / add-ref fields must accept
                // j/k as text; the overlay keymap otherwise treats them as
                // list movement. Quit and unsaved-requirement confirmations
                // always take precedence.
                if (app.workspace_panel.is_form() || app.dir_picker.is_form())
                    && !app.quit_pending_confirm
                    && !app.has_unsaved_requirement_prompt()
                {
                    match (key_event.code, key_event.modifiers) {
                        (KeyCode::Char('q' | 'Q'), modifiers)
                            if modifiers.contains(KeyModifiers::CONTROL) =>
                        {
                            app.handle_action(Action::Quit)?;
                        }
                        (KeyCode::Esc, _) => {
                            app.handle_action(Action::OverlayCancel)?;
                        }
                        (KeyCode::Enter, _) => {
                            app.handle_action(Action::OverlayConfirm)?;
                        }
                        (KeyCode::Backspace, _) => {
                            app.handle_action(Action::OverlayBackspace)?;
                        }
                        (KeyCode::Delete, _) => {
                            if app.dir_picker.is_form() {
                                app.dir_picker.delete_char();
                            } else {
                                app.workspace_panel.delete_char();
                            }
                        }
                        (KeyCode::Char('u' | 'U'), modifiers)
                            if modifiers.contains(KeyModifiers::CONTROL) =>
                        {
                            if app.dir_picker.is_form() {
                                app.dir_picker.clear_input();
                            } else {
                                app.workspace_panel.clear_active_field();
                            }
                        }
                        (KeyCode::Char('w' | 'W'), modifiers)
                            if modifiers.contains(KeyModifiers::CONTROL) =>
                        {
                            if app.dir_picker.is_form() {
                                app.dir_picker.delete_word_back();
                            } else {
                                app.workspace_panel.delete_word_back();
                            }
                        }
                        (KeyCode::Char('a' | 'A'), modifiers)
                            if modifiers.contains(KeyModifiers::CONTROL) =>
                        {
                            if app.dir_picker.is_form() {
                                app.dir_picker
                                    .move_cursor(authoring_tab::CursorMotion::Home);
                            } else {
                                app.workspace_panel
                                    .move_cursor(authoring_tab::CursorMotion::Home);
                            }
                        }
                        (KeyCode::Char('e' | 'E'), modifiers)
                            if modifiers.contains(KeyModifiers::CONTROL) =>
                        {
                            if app.dir_picker.is_form() {
                                app.dir_picker.move_cursor(authoring_tab::CursorMotion::End);
                            } else {
                                app.workspace_panel
                                    .move_cursor(authoring_tab::CursorMotion::End);
                            }
                        }
                        (KeyCode::Left, _) => {
                            if app.dir_picker.is_form() {
                                app.dir_picker
                                    .move_cursor(authoring_tab::CursorMotion::Left);
                            } else {
                                app.workspace_panel
                                    .move_cursor(authoring_tab::CursorMotion::Left);
                            }
                        }
                        (KeyCode::Right, _) => {
                            if app.dir_picker.is_form() {
                                app.dir_picker
                                    .move_cursor(authoring_tab::CursorMotion::Right);
                            } else {
                                app.workspace_panel
                                    .move_cursor(authoring_tab::CursorMotion::Right);
                            }
                        }
                        (KeyCode::Home, _) => {
                            if app.dir_picker.is_form() {
                                app.dir_picker
                                    .move_cursor(authoring_tab::CursorMotion::Home);
                            } else {
                                app.workspace_panel
                                    .move_cursor(authoring_tab::CursorMotion::Home);
                            }
                        }
                        (KeyCode::End, _) => {
                            if app.dir_picker.is_form() {
                                app.dir_picker.move_cursor(authoring_tab::CursorMotion::End);
                            } else {
                                app.workspace_panel
                                    .move_cursor(authoring_tab::CursorMotion::End);
                            }
                        }
                        (KeyCode::Tab | KeyCode::Down, _) => {
                            if !app.dir_picker.is_form() {
                                app.workspace_panel.focus_next_field();
                            }
                        }
                        (KeyCode::BackTab | KeyCode::Up, _) => {
                            if !app.dir_picker.is_form() {
                                app.workspace_panel.focus_prev_field();
                            }
                        }
                        (KeyCode::Char(ch), modifiers)
                            if !ch.is_control()
                                && (modifiers.is_empty() || modifiers == KeyModifiers::SHIFT) =>
                        {
                            if app.dir_picker.is_form() {
                                app.dir_picker.insert_char(ch);
                            } else {
                                app.workspace_panel.insert_char(ch);
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                if app.handle_feature_tag_key(key_event) {
                    continue;
                }
                if app.handle_requirement_search_key(key_event) {
                    continue;
                }
                if app.handle_requirement_doc_search_key(key_event) {
                    continue;
                }
                if app.handle_feature_browser_key(key_event) {
                    continue;
                }
                if app.handle_test_points_fe_search_key(key_event) {
                    continue;
                }
                if app.handle_agent_title_rename_key(key_event) {
                    continue;
                }
                if app.handle_ai_sidebar_search_key(key_event) {
                    continue;
                }
                if app.handle_chat_search_key(key_event) {
                    continue;
                }
                if app.handle_mindmap_search_key(key_event) {
                    continue;
                }
                if let Some(action) = Action::from_key_event(
                    key_event,
                    KeyContext {
                        step_keyword_picker_active: app.step_keyword_picker.is_some(),
                        step_input_active: app.step_input_active,
                        external_change_prompt_active: app.has_external_change_prompt(),
                        agent_change_prompt_active: app.has_agent_change_prompt(),
                        active_tab: app.active_tab,
                        view_stage: app.view_stage,
                        explore_edit_mode: app.explore_edit_mode,
                        pending_char: app.pending_char,
                        mindmap_focus: app.mindmap_focus,
                        mindmap_ai_panel_visible: app.mindmap_ai_panel_visible,
                        ai_input_focused: app.ai_input_focused,
                        ai_composer_button_focused: app.ai_composer_button_focused,
                        ai_sidebar_focused: app.ai_sidebar_focused,
                        ai_sidebar_visible: app.ai_sidebar_visible,
                        slash_suggestion_active: app.slash_suggestion_accepts_keyboard(),
                        mention_popup_active: app.mention_popup_accepts_keyboard(),
                        auth_panel_active: app.auth_panel_active,
                        model_panel_active: app.model_panel_active,
                        model_panel_adding: app.model_panel_mode == app::ModelPanelMode::Adding
                            || app.model_panel_mode == app::ModelPanelMode::Editing,
                        session_panel_active: app.session_panel_active,
                        history_search_active: app.history_search.is_some(),
                        composer_editor_active: app.composer_editor.is_some(),
                        change_summary_visible: app.change_summary_visible,
                        ai_status_waiting: app.agent().status == crate::app::AiStatus::Waiting,
                        scenario_dropdown_open: app.scenario_dropdown_open,
                        approval_panel_active: app.approval_panel_active,
                        agent_profile_panel_active: app.agent_profile_panel_active,
                        agent_panel_search_active: app.agent_panel_search_active,
                        requirements_focus: app.authoring_ui.focus,
                        requirements_editor_mode: app.authoring_ui.editor_mode,
                        requirements_linked_mode: app.requirements_linked_mode(),
                        test_points_focus: app.test_points_ui.focus,
                        test_points_editing: app.test_points_ui.editing,
                        delete_confirmation_active: app.pending_delete.is_some(),
                        requirements_overlay_active: app.authoring_ui.overlay_active(),
                        requirements_text_overlay: app.authoring_ui.overlay_accepts_text(),
                        requirements_list_overlay: app.authoring_ui.overlay_is_list(),
                        generation_scope_prompt_active: app.generation_scope_prompt.is_some(),
                        quit_pending_confirm: app.quit_pending_confirm,
                        ai_interrupt_confirm: app.ai_interrupt_confirm,
                        acp_permission_pending: app.has_acp_permission_prompt(),
                        project_switch_active: !matches!(
                            app.project_switch.overlay,
                            crate::project_context::SwitchOverlay::None
                        ) || ((app.workspace_panel.is_active()
                            || app.dir_picker.is_active())
                            && !app.has_unsaved_requirement_prompt()),
                        command_line_active: app.command_line.is_some(),
                        // Selection was already handled above for Ctrl+C.
                        has_copyable_selection: false,
                    },
                ) {
                    if matches!(action, Action::AiInterruptConfirm)
                        && key_event.code == KeyCode::Enter
                        && app.ai_interrupt_selection == 1
                    {
                        app.handle_action(Action::AiInterruptDismiss)?;
                    } else {
                        app.handle_action(action)?;
                    }
                }
            }
            Event::Mouse(mouse_event) => {
                app.handle_mouse_event(
                    mouse_event.kind,
                    mouse_event.column,
                    mouse_event.row,
                    mouse_event.modifiers,
                )?;
            }
            // The full-screen image viewer has no text input, and a paste
            // must not edit the draft or document beneath it.
            Event::Paste(_)
                if app.screenshot.visible
                    || app.pending_delete.is_some()
                    || app.quit_pending_confirm
                    || app.ai_interrupt_confirm
                    || (app.has_acp_permission_prompt() && !app.agent_profile_panel_active)
                    || app.has_agent_change_prompt()
                    || app.has_external_change_prompt()
                    || app.action_overflow_menu.is_some()
                    || app.has_unsaved_requirement_prompt() => {}
            Event::Paste(text)
                if matches!(
                    app.project_switch.overlay,
                    crate::project_context::SwitchOverlay::OpenPath { .. }
                ) =>
            {
                for ch in single_line_paste(&text).chars() {
                    app.project_switch.append_path_input(ch);
                }
            }
            Event::Paste(_)
                if !matches!(
                    app.project_switch.overlay,
                    crate::project_context::SwitchOverlay::None
                ) => {}
            Event::Paste(text) if app.authoring_ui.overlay_accepts_text() => {
                for ch in single_line_paste(&text).chars() {
                    app.authoring_ui.overlay_insert_char(ch);
                }
            }
            Event::Paste(text)
                if app.agent_profile_panel_active && app.agent_panel_search_active =>
            {
                app.agent_panel_search_query
                    .push_str(&single_line_paste(&text));
                app.agent_profile_panel_selection = 0;
            }
            Event::Paste(text) if app.help_guide.active && app.help_guide.search_active => {
                app.help_guide.search_query.paste(&single_line_paste(&text));
                app.help_guide.refresh_search(true);
            }
            Event::Paste(text) if app.command_palette.active => {
                app.command_palette.query.paste(&single_line_paste(&text));
                app.command_palette.selection = 0;
            }
            Event::Paste(text) if app.command_line.is_some() => {
                if let Some(input) = &mut app.command_line {
                    input.paste(&single_line_paste(&text));
                }
            }
            Event::Paste(text) if app.agent_title_rename.is_some() => {
                app.paste_agent_title(&text);
            }
            Event::Paste(text)
                if (app.workspace_panel.is_form() || app.dir_picker.is_form())
                    && !app.quit_pending_confirm
                    && !app.has_unsaved_requirement_prompt() =>
            {
                for ch in text.chars().filter(|ch| !ch.is_control()) {
                    if app.dir_picker.is_form() {
                        app.dir_picker.insert_char(ch);
                    } else {
                        app.workspace_panel.insert_char(ch);
                    }
                }
            }
            Event::Paste(_)
                if (app.workspace_panel.is_active() || app.dir_picker.is_active())
                    && !app.quit_pending_confirm
                    && !app.has_unsaved_requirement_prompt() => {}
            Event::Paste(_)
                if app.auth_panel_active
                    || app.session_panel_active
                    || app.agent_profile_panel_active
                    || app.approval_panel_active
                    || app.settings_panel_active
                    || (app.authoring_ui.requirement_picker_open
                        && !app.authoring_ui.search_active)
                    || app.help_guide.active
                    || (app.model_panel_active
                        && app.model_panel_mode == app::ModelPanelMode::List)
                    || app.agent().acp_controls_ui.picker_active()
                    || app.change_summary_visible
                    || app.generation_scope_prompt.is_some()
                    || app.step_keyword_picker.is_some()
                    || app.authoring_ui.overlay_active() => {}
            Event::Paste(text)
                if app.model_panel_active && app.model_panel_mode != app::ModelPanelMode::List =>
            {
                for ch in text.chars().filter(|ch| !ch.is_control()) {
                    app.handle_action(Action::ModelPanelFormInsert(ch))?;
                }
            }
            Event::Paste(text)
                if app.active_tab == crate::app::MainTab::Explore
                    && app.feature_browser.searching =>
            {
                app.paste_feature_browser_search(&text);
            }
            Event::Paste(text)
                if app.active_tab == app::MainTab::Ai
                    && app.ai_sidebar_focused
                    && app.ai_sidebar_searching
                    && !app.ai_input_focused =>
            {
                app.ai_sidebar_query.push_str(&single_line_paste(&text));
                app.ai_sidebar_search_selection = 0;
            }
            Event::Paste(text) if app.is_requirements_linked_inline_edit_active() => {
                for ch in single_line_paste(&text).chars() {
                    app.linked_test_points_ui.insert_char(ch);
                }
            }
            Event::Paste(text)
                if app.step_input_active
                    && matches!(
                        app.active_tab,
                        app::MainTab::Explore | app::MainTab::MindMap
                    ) =>
            {
                if app.feature_source_mode {
                    let source: String = text
                        .replace("\r\n", "\n")
                        .replace('\r', "\n")
                        .chars()
                        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
                        .collect();
                    app.paste_step_input(&source);
                } else {
                    app.paste_step_input(&single_line_paste(&text));
                }
            }
            Event::Paste(text)
                if (app.active_tab == crate::app::MainTab::Requirements
                    || app.authoring_ui.requirement_picker_open)
                    && app.authoring_ui.search_active =>
            {
                app.paste_requirement_search(&text);
            }
            Event::Paste(text) if app.active_tab == crate::app::MainTab::Requirements => {
                if app.authoring_ui.focus == crate::authoring_tab::RequirementsFocus::Editor
                    && app.authoring_ui.editor_mode
                        == crate::authoring_tab::RequirementsEditorMode::Insert
                    && !app.authoring_ui.overlay_active()
                {
                    for ch in text.replace("\r\n", "\n").replace('\r', "\n").chars() {
                        match ch {
                            '\n' => app.authoring_ui.insert_newline(),
                            '\t' => app.authoring_ui.insert_char('\t'),
                            ch if !ch.is_control() => app.authoring_ui.insert_char(ch),
                            _ => {}
                        }
                    }
                }
            }
            Event::Paste(text)
                if app.active_tab == crate::app::MainTab::TestPoints
                    && app.test_points_ui.fe_search_active =>
            {
                app.test_points_ui
                    .fe_search
                    .paste(&single_line_paste(&text));
                if app.test_points_ui.focus != crate::test_points_tab::TestPointsFocus::FeList {
                    app.find_test_point(0);
                }
            }
            Event::Paste(text)
                if app.active_tab == crate::app::MainTab::TestPoints
                    && app.test_points_ui.editing =>
            {
                for ch in text.replace("\r\n", "\n").replace('\r', "\n").chars() {
                    if !ch.is_control() || ch == '\n' || ch == '\t' {
                        app.handle_action(Action::Insert(ch))?;
                    }
                }
            }
            Event::Paste(text)
                if app.active_tab == app::MainTab::Requirements
                    && app.authoring_ui.doc_search_active =>
            {
                app.authoring_ui
                    .doc_search_query
                    .paste(&single_line_paste(&text));
                app.authoring_ui.refresh_doc_search(true);
            }
            Event::Paste(text) if app.mindmap_search_active => {
                app.mindmap_search_query.paste(&single_line_paste(&text));
                app.sync_mindmap_search_filter();
            }
            Event::Paste(text) if app.chat_search_active => {
                app.chat_search_query.paste(&single_line_paste(&text));
                app.refresh_chat_search_matches(false);
            }
            Event::Paste(text) if app.history_search.is_some() => {
                for ch in text.chars().filter(|ch| !ch.is_control()) {
                    app.handle_action(Action::AiHistorySearchInsert(ch))?;
                }
            }
            Event::Paste(text) if app.composer_editor.is_some() => {
                app.handle_action(Action::AiPaste(text))?;
            }
            Event::Paste(text)
                if app.ai_input_focused
                    && (app.active_tab == app::MainTab::Ai
                        || (app.active_tab == app::MainTab::MindMap
                            && app.mindmap_focus == app::MindMapFocus::AiPanel)) =>
            {
                app.handle_action(Action::AiPaste(text))?;
            }
            _ => {}
        }
        if app.should_quit {
            break;
        }
    }

    if let Some((btn, col, row, modifiers)) = pending_mouse_drag.take() {
        app.handle_mouse_event(MouseEventKind::Drag(btn), col, row, modifiers)?;
        *needs_redraw = true;
    }
    if let Some((kind, col, row, modifiers, count)) = pending_scroll.take() {
        *needs_redraw |= app.handle_mouse_scroll_burst(kind, col, row, modifiers, count)?;
    }
    if pending_resize.is_some() {
        if app.active_tab == app::MainTab::Explore
            && app.explore_focus == app::ColumnFocus::Details
            && app
                .selected_timeline_item()
                .is_some_and(|item| item.part.is_some())
        {
            app.explore_details_reveal = true;
        }
        *needs_redraw = true;
    }
    if let Some((col, row, modifiers)) = pending_mouse_move {
        let prev_hover = app.hover_visual_fingerprint();
        app.handle_mouse_event(MouseEventKind::Moved, col, row, modifiers)?;
        if prev_hover != app.hover_visual_fingerprint() {
            *hover_dirty = true;
        }
    }
    Ok(())
}

/// Waits briefly for agent backends to release their processes.
///
/// The TUI is already gone when this runs, so a slow agent container costs a
/// status line in the terminal rather than a frozen screen. Whatever has not
/// finished by the deadline is still reaped by the ordinary drop path.
fn stop_agents(app: &mut App) {
    const GRACE: Duration = Duration::from_secs(2);
    app.request_agent_shutdown();
    let deadline = std::time::Instant::now() + GRACE;
    let mut announced = false;
    while app.agent_shutdown_pending() && std::time::Instant::now() < deadline {
        if !announced {
            println!("teshi: stopping agent sessions...");
            let _ = io::stdout().flush();
            announced = true;
        }
        std::thread::sleep(Duration::from_millis(20));
        app.poll_agent_shutdown();
    }
}

fn standalone_diagnostic(
    error: &anyhow::Error,
    reason: &'static str,
) -> (teshi_core::diagnostics::Id, String) {
    use teshi_core::diagnostics::{Entry, Operation};
    let op = Operation::new(Entry::Tui, false);
    op.record("tui", "daemon_connect", "fallback", serde_json::json!({
        "event":"fallback_triggered", "trigger_reason": reason, "from_branch":"agent_daemon", "to_branch":"standalone",
    }));
    (
        op.operation_id,
        format!(
            "Standalone fallback [diagnostics {}]. Agent daemon unavailable: {error}",
            op.operation_id
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::{DisableAppMouseCapture, EnableAppMouseCapture, write_diagnostic_event};
    use crossterm::Command;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn paste_follows_active_input_and_never_submits_or_leaks_through_confirmation() {
        use std::time::Duration;
        struct Source(Option<Event>);
        impl super::TerminalEventSource for Source {
            fn next_event(&mut self, _: Duration) -> anyhow::Result<Option<Event>> {
                Ok(self.0.take())
            }
        }
        let mut app = crate::app::App::from_args().unwrap();
        let send = |app: &mut crate::app::App, event: Event| {
            super::drain_terminal_events(
                app,
                &mut Source(Some(event)),
                Duration::ZERO,
                None,
                &mut false,
                &mut false,
            )
            .unwrap();
        };
        app.command_line = Some(Default::default());
        send(&mut app, Event::Paste("mOdeL\r\n".into()));
        assert_eq!(app.command_line.take().unwrap().text(), "mOdeL");
        app.project_switch.begin_open_path();
        send(&mut app, Event::Paste("项目/路径 a".into()));
        assert_eq!(app.project_switch.path_input(), Some("项目/路径 a"));
        app.project_switch.cancel();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = false;
        app.ai_sidebar_focused = true;
        app.ai_sidebar_searching = true;
        send(&mut app, Event::Paste("one\ntwo".into()));
        app.quit_pending_confirm = true;
        send(&mut app, Event::Paste("ignored".into()));
        assert_eq!(app.ai_sidebar_query, "one two");
    }

    #[test]
    fn mouse_capture_uses_multiplexer_compatible_modes() {
        let mut enable = String::new();
        EnableAppMouseCapture.write_ansi(&mut enable).unwrap();
        assert_eq!(
            enable,
            "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1015h\x1b[?1006h"
        );

        let mut disable = String::new();
        DisableAppMouseCapture.write_ansi(&mut disable).unwrap();
        assert_eq!(
            disable,
            "\x1b[?1006l\x1b[?1015l\x1b[?1003l\x1b[?1002l\x1b[?1000l"
        );
    }

    #[test]
    fn diagnostic_events_redact_typed_and_pasted_text() {
        let secret = "sk-secret-value";
        let mut output = Vec::new();

        write_diagnostic_event(
            &mut output,
            &Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)),
        )
        .unwrap();
        write_diagnostic_event(&mut output, &Event::Paste(secret.to_string())).unwrap();

        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("Char(<redacted>)"));
        assert!(output.contains("Paste(<redacted>)"));
        assert!(!output.contains(secret));
    }

    #[test]
    fn event_drain_ignores_key_release_and_coalesces_scroll_without_dropping_keys() {
        use crossterm::event::{KeyEventKind, KeyEventState, MouseEvent, MouseEventKind};
        use std::collections::VecDeque;
        use std::time::Duration;

        struct VecSource(VecDeque<Event>);
        impl super::TerminalEventSource for VecSource {
            fn next_event(&mut self, _timeout: Duration) -> anyhow::Result<Option<Event>> {
                Ok(self.0.pop_front())
            }
        }

        let mut app = crate::app::App::from_args().unwrap();
        app.active_tab = crate::app::MainTab::Ai;

        // 1. KeyRelease and Focus events must NOT trigger a redraw.
        let mut release_src = VecSource(VecDeque::from([
            Event::Key(KeyEvent {
                code: KeyCode::Down,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Release,
                state: KeyEventState::NONE,
            }),
            Event::FocusGained,
            Event::FocusLost,
        ]));
        let mut needs_redraw = false;
        let mut hover_dirty = false;
        super::drain_terminal_events(
            &mut app,
            &mut release_src,
            Duration::ZERO,
            None,
            &mut needs_redraw,
            &mut hover_dirty,
        )
        .unwrap();
        assert!(!needs_redraw, "release/focus events must not force redraw");
        assert!(!hover_dirty);

        // 2. Interleaved mouse moves + typed keys must never drop a single keystroke.
        app.ai_input_focused = true;
        let mut mixed_src = VecSource(VecDeque::from([
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column: 1,
                row: 1,
                modifiers: KeyModifiers::NONE,
            }),
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column: 2,
                row: 2,
                modifiers: KeyModifiers::NONE,
            }),
            Event::Key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE)),
            Event::Key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE)),
            Event::Key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE)),
        ]));
        super::drain_terminal_events(
            &mut app,
            &mut mixed_src,
            Duration::ZERO,
            None,
            &mut needs_redraw,
            &mut hover_dirty,
        )
        .unwrap();
        assert!(needs_redraw);
        assert_eq!(app.agent().input.text(), "hi!");
    }

    #[test]
    fn long_input_burst_preserves_all_keys_and_skips_clamped_wheel_redraw() {
        use crossterm::event::{
            Event, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind,
        };
        use std::{collections::VecDeque, time::Duration};
        struct Source(VecDeque<Event>);
        impl super::TerminalEventSource for Source {
            fn next_event(&mut self, _: Duration) -> anyhow::Result<Option<Event>> {
                Ok(self.0.pop_front())
            }
        }
        let mut app = crate::app::App::from_args().unwrap();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = true;
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
        term.draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let rect = app.chat_history_rect.unwrap();
        let wheel = Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: rect.x + 1,
            row: rect.y + 1,
            modifiers: KeyModifiers::NONE,
        });
        let mut events = Source(VecDeque::from([wheel.clone(), wheel]));
        let mut dirty = false;
        let mut hover = false;
        super::drain_terminal_events(
            &mut app,
            &mut events,
            Duration::ZERO,
            None,
            &mut dirty,
            &mut hover,
        )
        .unwrap();
        assert!(!dirty && !hover);
        let text = "abcd".repeat(256);
        for ch in text.chars() {
            events.0.push_back(Event::Resize(120, 40));
            events.0.push_back(Event::Key(KeyEvent::new(
                KeyCode::Char(ch),
                KeyModifiers::NONE,
            )));
        }
        while !events.0.is_empty() {
            dirty = false;
            super::drain_terminal_events(
                &mut app,
                &mut events,
                Duration::ZERO,
                None,
                &mut dirty,
                &mut hover,
            )
            .unwrap();
            assert!(dirty);
            term.draw(|frame| crate::ui::render(frame, &mut app))
                .unwrap();
        }
        assert_eq!(app.agent().input.text(), text);
    }

    #[test]
    fn idle_mouse_move_over_empty_space_does_not_mark_hover_dirty() {
        use crossterm::event::{MouseEvent, MouseEventKind};
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        use std::collections::VecDeque;
        use std::time::Duration;

        struct VecSource(VecDeque<Event>);
        impl super::TerminalEventSource for VecSource {
            fn next_event(&mut self, _timeout: Duration) -> anyhow::Result<Option<Event>> {
                Ok(self.0.pop_front())
            }
        }

        let mut app = crate::app::App::from_args().unwrap();
        app.active_tab = crate::app::MainTab::Ai;
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();
        let rect = app.chat_history_rect.expect("chat history rect");

        // Moving across non-interactive cells inside chat history must not dirty hover.
        let mut empty_src = VecSource(VecDeque::from([Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: rect.x + 5,
            row: rect.y + 5,
            modifiers: KeyModifiers::NONE,
        })]));
        let mut needs_redraw = false;
        let mut hover_dirty = false;
        super::drain_terminal_events(
            &mut app,
            &mut empty_src,
            Duration::ZERO,
            None,
            &mut needs_redraw,
            &mut hover_dirty,
        )
        .unwrap();
        assert!(!needs_redraw);
        assert!(
            !hover_dirty,
            "moving over empty chat area must not trigger hover redraw"
        );

        // Moving onto a top-bar tab MUST mark hover_dirty.
        let mut tab_src = VecSource(VecDeque::from([Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 2,
            row: 0,
            modifiers: KeyModifiers::NONE,
        })]));
        super::drain_terminal_events(
            &mut app,
            &mut tab_src,
            Duration::ZERO,
            None,
            &mut needs_redraw,
            &mut hover_dirty,
        )
        .unwrap();
        assert!(
            hover_dirty,
            "entering an interactive tab must trigger hover redraw"
        );
    }
}
