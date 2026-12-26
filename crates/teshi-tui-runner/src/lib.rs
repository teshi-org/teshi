//! Real terminal automation for Teshi scenario runners.

pub mod preview;
pub mod scenario;

use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use tui_test::{
    KeyAction, MouseAction, MouseButton, MouseOptions, OpenOptions, Operation, OperationResult,
    RunOptions, Session,
};

/// Delay after writing a lone Escape so the application consumes it before the
/// next key byte can arrive in the same read and be parsed as an Alt prefix.
// Crossterm folds a following byte into the Escape read (ESC + q becomes
// Alt+q), which silently swallows both keys. The settling delay must outlast a
// busy frame, so it is generous rather than minimal.
const ESCAPE_SETTLE_MS: u64 = 250;

/// Optional environment variable (in milliseconds) that sets a minimum floor
/// for PTY wait assertions in slower CI environments while keeping local runs
/// fast. Short negative/expiry-contract waits below `MIN_SCALED_TIMEOUT_MS`
/// remain untouched so intentional timeout tests stay fast.
const EXPECT_TIMEOUT_ENV: &str = "CI_EXPECT_TIMEOUT";
const MIN_SCALED_TIMEOUT_MS: u64 = 500;
const MAX_TIMEOUT_MS: u64 = 120_000;

#[derive(Debug)]
struct ViewportTimeout {
    summary: String,
    screen: String,
}

impl std::fmt::Display for ViewportTimeout {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}\n{}", self.summary, self.screen)
    }
}

impl std::error::Error for ViewportTimeout {}

/// Executable configuration; arguments are passed directly without a shell.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    /// Executable path or name resolved through PATH.
    pub program: String,
    /// Individual executable arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional application working directory.
    pub cwd: Option<String>,
    /// Environment overrides for the child only.
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Terminal width in cells.
    pub cols: u16,
    /// Terminal height in cells.
    pub rows: u16,
}

/// An owned application session, closed when dropped.
pub struct Terminal {
    session: Session,
    process_id: Option<u32>,
    frame_receipt: Option<std::path::PathBuf>,
}

/// Artifact filenames written for one captured terminal viewport.
#[derive(Debug, Clone)]
pub struct Frame {
    /// SVG viewport written by the terminal backend.
    pub svg: String,
    /// PNG preview rendered from the SVG.
    pub png: String,
    /// Plain-text viewport.
    pub text: String,
}

impl Terminal {
    /// Launches an application in a real pseudo-terminal.
    ///
    /// Teshi launches default `TESHI_NO_CHAT_TITLES=1` and `TESHI_STANDALONE=1`
    /// unless the caller already set those keys. Isolated fixtures count turns
    /// and assert on `Agent N` labels; the user-level daemon would rename
    /// sessions and park runtimes outside the PTY.
    ///
    /// # Errors
    /// Returns an error for invalid dimensions, an empty program, or PTY/spawn failure.
    pub fn launch(config: Launch) -> Result<Self> {
        validate_size(config.cols, config.rows)?;
        if config.program.trim().is_empty() {
            bail!("TUI executable must not be empty");
        }
        if std::env::var("TESHI_ENFORCE_TEST_ISOLATION").as_deref() == Ok("1")
            && std::env::var_os("TESHI_SELF_TEST_BIN").is_some_and(|binary| {
                dunce::canonicalize(binary).ok() == dunce::canonicalize(&config.program).ok()
            })
        {
            let environment: std::collections::BTreeMap<_, _> = config
                .env
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str()))
                .collect();
            for key in [
                "TESHI_APP_DATA_DIR",
                "TESHI_SESSION_DIR",
                "TESHI_ACP_STORE_DIR",
            ] {
                anyhow::ensure!(
                    environment
                        .get(key)
                        .is_some_and(|value| !value.trim().is_empty()),
                    "self-test launch must explicitly isolate {key}"
                );
            }
        }
        let mut environment = config.env;
        // An automatic conversation title costs one extra model call and
        // renames the conversation. Scripted fixtures count turns and assert on
        // labels, so the harness keeps titles off unless a test opts in.
        if !environment
            .iter()
            .any(|(key, _)| key == "TESHI_NO_CHAT_TITLES")
        {
            environment.push(("TESHI_NO_CHAT_TITLES".into(), "1".into()));
        }
        // Isolated PTY tests own the in-process ACP/Native runtime. The
        // user-level agent daemon would mint `Session s-…` titles and park
        // turns outside the fixture, so the harness stays standalone unless a
        // test opts in with TESHI_STANDALONE=0.
        if !environment.iter().any(|(key, _)| key == "TESHI_STANDALONE") {
            environment.push(("TESHI_STANDALONE".into(), "1".into()));
        }
        let mut terminal = Self {
            session: Session::new("teshi-tui"),
            process_id: None,
            frame_receipt: environment
                .iter()
                .rev()
                .find(|(key, _)| key == "TESHI_TEST_FRAME_PATH")
                .map(|(_, value)| std::path::PathBuf::from(value)),
        };
        let defaults = OpenOptions::default();
        let opened = terminal.session.run(RunOptions {
            program: config.program,
            args: config.args,
            // Windows ConPTY can start a child with an unusable console when
            // handed a verbatim canonical cwd (\\?\); simplify only safe paths.
            cwd: config.cwd.map(|cwd| {
                dunce::simplified(std::path::Path::new(&cwd))
                    .to_string_lossy()
                    .into_owned()
            }),
            env: environment,
            cols: config.cols,
            rows: config.rows,
            backend: defaults.backend,
            profile: defaults.profile,
            // Full-screen applications do not emit shell readiness markers.
            wait_ready: Some(false),
            restart: false,
            timeouts: defaults.timeouts,
            recording: defaults.recording,
        })?;
        terminal.process_id = opened.shell_pid;
        Ok(terminal)
    }

    /// Returns the owned application PID when the PTY backend provides it.
    pub fn process_id(&self) -> Option<u32> {
        self.process_id
    }

    /// Writes text verbatim to the application.
    ///
    /// # Errors
    /// Returns a PTY input or session error.
    pub fn write(&self, text: &str) -> Result<()> {
        self.session
            .execute(Operation::Write { data: text.into() })?;
        Ok(())
    }

    /// Presses a named key or key combination supported by tui-test.
    ///
    /// # Errors
    /// Returns an error for unsupported keys or failed input.
    pub fn key(&self, key: &str) -> Result<()> {
        validate_key(key)?;
        self.session.execute(Operation::Key {
            keys: vec![key.into()],
            action: KeyAction::Press,
        })?;
        // A lone Escape is the byte 0x1b. Crossterm parses it as an Alt prefix
        // when the next key byte lands in the same read (`\x1b` + `q` becomes
        // Alt+q), which swallows the Escape and misinterprets the follow-up
        // key. Byte-stream PTYs (Linux) race here; ConPTY (Windows) delivers
        // discrete key records and cannot merge. Let the application consume
        // the Escape before the scenario writes the next key.
        if key == "Escape" {
            std::thread::sleep(Duration::from_millis(ESCAPE_SETTLE_MS));
        }
        Ok(())
    }

    /// Changes the PTY viewport dimensions.
    ///
    /// # Errors
    /// Returns an error for invalid dimensions or failed resizing.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        validate_size(cols, rows)?;
        self.session.execute(Operation::Resize { cols, rows })?;
        Ok(())
    }

    /// Returns the rendered viewport, excluding scrollback history.
    ///
    /// # Errors
    /// Returns a session or terminal observation error.
    pub fn screen(&self) -> Result<String> {
        match self.session.execute(Operation::Text { full: false })? {
            OperationResult::Text(text) => Ok(text),
            _ => bail!("terminal backend returned an unexpected screen result"),
        }
    }

    /// Saves the current styled terminal viewport as an SVG screenshot.
    ///
    /// # Errors
    /// Returns terminal observation or screenshot file errors.
    pub fn screenshot(&self, path: &std::path::Path) -> Result<()> {
        self.session.execute(Operation::Screenshot {
            full: false,
            path: Some(path.to_string_lossy().into_owned()),
            zoom: None,
            background: None,
        })?;
        Ok(())
    }

    /// Writes `<stem>.svg`, a `<stem>.png` preview, and `<stem>.txt` into `directory`.
    ///
    /// The text viewport proves what the step displayed even when a terminal
    /// client cannot render graphics, so every capture carries all three.
    ///
    /// # Errors
    /// Returns errors for an invalid stem, terminal observation failures, an
    /// oversized viewport, or unreadable SVG output.
    pub fn capture_frame(&self, directory: &std::path::Path, stem: &str) -> Result<Frame> {
        anyhow::ensure!(
            !stem.is_empty() && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "invalid capture stem"
        );
        std::fs::create_dir_all(directory)?;
        let frame = Frame {
            svg: format!("{stem}.svg"),
            png: format!("{stem}.png"),
            text: format!("{stem}.txt"),
        };
        std::fs::write(directory.join(&frame.text), self.screen()?)?;
        self.screenshot(&directory.join(&frame.svg))?;
        preview::render_svg(&directory.join(&frame.svg), &directory.join(&frame.png))?;
        Ok(frame)
    }

    /// Waits for text to become visible or absent in the current viewport.
    ///
    /// When `CI_EXPECT_TIMEOUT` is set to a millisecond floor, waits of at
    /// least 500ms are raised to at least that floor (capped at 120000ms).
    /// For bounded loop probes that expect occasional timeouts, use
    /// [`Self::probe_text`] instead.
    ///
    /// # Errors
    /// Returns an error for timeouts outside 1–120000ms, observation failure, or expiry.
    pub fn expect_text(&self, text: &str, visible: bool, timeout_ms: u64) -> Result<()> {
        let timeout_ms = effective_timeout_ms(timeout_ms)?;
        if text.is_empty() {
            bail!("screen assertion requires nonempty text and a positive timeout");
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let screen = self.screen()?;
            if screen.contains(text) == visible {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(ViewportTimeout {
                    summary: format!(
                        "timed out after {timeout_ms}ms waiting for {text:?} visible={visible}"
                    ),
                    screen,
                }
                .into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Polls for text to become visible or absent within an unscaled timeout.
    ///
    /// Unlike [`Self::expect_text`], this helper never applies `CI_EXPECT_TIMEOUT`
    /// scaling and returns `Ok(false)` on expiry rather than failing. Use it for
    /// bounded loop probes (such as cycling narrow panes) while propagating PTY
    /// observation errors.
    ///
    /// # Errors
    /// Returns an error for timeouts outside 1–120000ms, empty text, or PTY
    /// observation failure.
    pub fn probe_text(&self, text: &str, visible: bool, timeout_ms: u64) -> Result<bool> {
        validate_timeout(timeout_ms)?;
        if text.is_empty() {
            bail!("screen probe requires nonempty text and a positive timeout");
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let screen = self.screen()?;
            if screen.contains(text) == visible {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits for an explicit business condition over the current rendered viewport.
    ///
    /// Callers supply the actual result (focused field, selected row, closed
    /// modal), rather than treating an idle interval as application completion.
    /// Returns the matching viewport for assertions and diagnostic capture.
    ///
    /// # Errors
    /// Returns invalid timeout, observation or deadline errors with the last screen.
    pub fn expect_screen(
        &self,
        description: &str,
        timeout_ms: u64,
        mut condition: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        let timeout_ms = effective_timeout_ms(timeout_ms)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let screen = self.screen()?;
            if condition(&screen) {
                return Ok(screen);
            }
            if Instant::now() >= deadline {
                return Err(ViewportTimeout {
                    summary: format!("timed out after {timeout_ms}ms waiting for {description}"),
                    screen,
                }
                .into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits for a viewport condition to stay true across consecutive frames.
    ///
    /// # Errors
    /// Returns an error for invalid timing, observation failure, or expiry.
    pub fn expect_stable_text(
        &self,
        text: &str,
        visible: bool,
        timeout_ms: u64,
        stable_ms: u64,
    ) -> Result<()> {
        validate_timeout(timeout_ms)?;
        if text.is_empty() || stable_ms == 0 || stable_ms > timeout_ms {
            bail!("invalid stable viewport condition");
        }
        let timeout_ms = effective_timeout_ms(timeout_ms)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut matched_at = None;
        loop {
            if self.screen()?.contains(text) == visible {
                let matched = matched_at.get_or_insert_with(Instant::now);
                if matched.elapsed() >= Duration::from_millis(stable_ms) {
                    return Ok(());
                }
            } else {
                matched_at = None;
            }
            if Instant::now() >= deadline {
                bail!("viewport did not stabilize for {text:?} within {timeout_ms}ms");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Clicks the leftmost viewport cell rendering `text`.
    ///
    /// The coordinate is resolved from the live viewport rather than from the
    /// binding, so a click follows the layout across terminal resizes. The
    /// first matching line wins; close any overlay that duplicates `text`
    /// before clicking or the topmost copy receives the press.
    ///
    /// # Errors
    /// Returns errors for timeouts outside 1–120000ms, empty text, expiry
    /// without a match, or PTY write failure.
    pub fn click_text(&self, text: &str, timeout_ms: u64) -> Result<()> {
        if text.is_empty() {
            bail!("click target requires nonempty text");
        }
        self.click_where(&format!("{text:?}"), timeout_ms, |screen| {
            locate(screen, text)
        })
    }

    /// Left-clicks the cell chosen by `target` from the live viewport.
    ///
    /// `target` maps a viewport to a 1-based `(row, column)` cell, letting a
    /// caller pick a cell `click_text` cannot express, such as the last copy of
    /// a footer label or a row identified by several markers. When the launch
    /// opts into a completed-frame receipt, the click waits until `target`
    /// resolves to the same cell in both the PTY viewport and the application's
    /// last completed frame, so a press never lands on a partially drawn layout.
    ///
    /// # Errors
    /// Returns errors for timeouts outside 1–120000ms, expiry without an
    /// agreeing target, observation failure, or PTY write failure.
    pub fn click_where(
        &self,
        description: &str,
        timeout_ms: u64,
        target: impl Fn(&str) -> Option<(usize, usize)>,
    ) -> Result<()> {
        let timeout_ms = effective_timeout_ms(timeout_ms)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let screen = self.screen()?;
            if let Some((row, col)) = self.completed_click_location(&screen, &target)? {
                // SGR 1006 encodes 1-based row/column. Crossterm's mouse
                // parser needs a press and release pair for one click.
                self.write(&format!("\x1b[<0;{col};{row}M\x1b[<0;{col};{row}m"))?;
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(ViewportTimeout {
                    summary: format!(
                        "timed out after {timeout_ms}ms waiting for {description} to click"
                    ),
                    screen,
                }
                .into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn completed_click_location(
        &self,
        screen: &str,
        target: &impl Fn(&str) -> Option<(usize, usize)>,
    ) -> Result<Option<(usize, usize)>> {
        let observed = target(screen);
        let Some(path) = &self.frame_receipt else {
            return Ok(observed);
        };
        let Ok(bytes) = std::fs::read(path) else {
            return Ok(None);
        };
        #[derive(Deserialize)]
        struct Receipt {
            pid: u32,
            cols: u16,
            rows: u16,
            cells: Vec<Vec<String>>,
        }
        let Ok(receipt) = serde_json::from_slice::<Receipt>(&bytes) else {
            return Ok(None);
        };
        if self.process_id.is_some_and(|pid| pid != receipt.pid) {
            return Ok(None);
        }
        if let OperationResult::State(state) = self.session.execute(Operation::State)?
            && (state.cols, state.rows) != (receipt.cols, receipt.rows)
        {
            return Ok(None);
        }
        let completed = receipt
            .cells
            .iter()
            .map(|row| {
                let mut text = String::new();
                let mut skip = 0;
                for cell in row {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    text.push_str(cell);
                    skip = unicode_width::UnicodeWidthStr::width(cell.as_str()).saturating_sub(1);
                }
                text
            })
            .collect::<Vec<_>>()
            .join("\n");
        Ok(target(&completed).filter(|position| Some(*position) == observed))
    }

    /// Drags the left mouse button over the first viewport occurrence of `text`.
    ///
    /// The drag is resolved from the live viewport and emits SGR mouse press,
    /// motion, and release events. It is intended for text-selection acceptance
    /// tests; the selected text remains owned by the application under test.
    ///
    /// # Errors
    /// Returns errors for timeouts outside 1–120000ms, empty text, expiry
    /// without a match, or PTY write failure.
    pub fn drag_text(&self, text: &str, timeout_ms: u64) -> Result<()> {
        let timeout_ms = effective_timeout_ms(timeout_ms)?;
        if text.is_empty() {
            bail!("drag target requires nonempty text");
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let screen = self.screen()?;
            if let Some((row, col)) = locate(&screen, text) {
                let end_col = col + text.chars().count();
                self.session.execute(Operation::Mouse {
                    action: MouseAction::Drag {
                        x1: col.saturating_sub(1) as u16,
                        y1: row.saturating_sub(1) as u16,
                        x2: end_col.saturating_sub(1) as u16,
                        y2: row.saturating_sub(1) as u16,
                        options: MouseOptions::default(),
                    },
                })?;
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(ViewportTimeout {
                    summary: format!("timed out after {timeout_ms}ms waiting for {text:?} to drag"),
                    screen,
                }
                .into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Right-clicks the first viewport occurrence of `text`.
    ///
    /// The coordinate is resolved from the live viewport so the click follows
    /// the layout across terminal resizes. This is useful for pointer actions
    /// whose meaning depends on the clicked pane or selection.
    ///
    /// # Errors
    /// Returns errors for timeouts outside 1–120000ms, empty text, expiry
    /// without a match, or PTY write failure.
    pub fn right_click_text(&self, text: &str, timeout_ms: u64) -> Result<()> {
        let timeout_ms = effective_timeout_ms(timeout_ms)?;
        if text.is_empty() {
            bail!("right-click target requires nonempty text");
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let screen = self.screen()?;
            if let Some((row, col)) = locate(&screen, text) {
                self.session.execute(Operation::Mouse {
                    action: MouseAction::Click {
                        x: Some(col.saturating_sub(1) as u16),
                        y: Some(row.saturating_sub(1) as u16),
                        on_text: None,
                        options: MouseOptions::new(MouseButton::Right),
                        clicks: 1,
                    },
                })?;
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(ViewportTimeout {
                    summary: format!(
                        "timed out after {timeout_ms}ms waiting for {text:?} to right-click"
                    ),
                    screen,
                }
                .into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Sends a wheel event at a zero-based viewport cell.
    ///
    /// `up` selects the wheel-up direction. When `shift` is true, the event
    /// carries the terminal Shift modifier so applications that support
    /// horizontal wheel scrolling can distinguish it from vertical scrolling.
    /// The coordinates are intentionally explicit: unlike the framework's
    /// generic scroll action, this keeps wheel routing under the pointer
    /// observable in end-to-end tests.
    ///
    /// # Errors
    /// Returns a PTY input error.
    pub fn scroll_at(&self, col: u16, row: u16, up: bool, shift: bool) -> Result<()> {
        let direction = if up { 64 } else { 65 };
        let modifier = if shift { 4 } else { 0 };
        self.write(&format!(
            "\x1b[<{};{};{}M",
            direction + modifier,
            u32::from(col) + 1,
            u32::from(row) + 1
        ))
    }

    /// Waits for the application to exit with the expected code.
    ///
    /// # Errors
    /// Returns an error for timeouts outside 1–120000ms, expiry, or unexpected exit code.
    pub fn expect_exit(&self, code: i32, timeout_ms: u64) -> Result<()> {
        let timeout_ms = effective_timeout_ms(timeout_ms)?;
        // ExpectExitCode observes shell command markers; a directly spawned TUI
        // must instead use the actual process exit status.
        self.session.execute(Operation::WaitExit {
            timeout_ms: Some(timeout_ms),
        })?;
        match self.session.execute(Operation::State)? {
            OperationResult::State(state) if state.exited == Some(code) => Ok(()),
            OperationResult::State(state) => {
                bail!(
                    "expected application exit code {code}, got {:?}",
                    state.exited
                )
            }
            _ => bail!("terminal backend returned an unexpected process state"),
        }
    }

    /// Closes the owned PTY and application.
    ///
    /// # Errors
    /// Returns backend cleanup errors.
    pub fn close(&self) -> Result<()> {
        self.session.close()?;
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // Drop must also release a session after an assertion or launch error.
        let _ = self.session.close();
    }
}

fn validate_size(cols: u16, rows: u16) -> Result<()> {
    if cols == 0 || rows == 0 {
        bail!("terminal dimensions must be positive");
    }
    Ok(())
}

/// Resolves `text` to a 1-based (row, column) cell in `screen`.
///
/// The column counts characters, not bytes: control labels carry glyphs such as
/// `▾`, and a byte offset would aim the press to the right of the target.
fn locate(screen: &str, text: &str) -> Option<(usize, usize)> {
    screen.lines().enumerate().find_map(|(row, line)| {
        line.find(text)
            .map(|index| (row + 1, line[..index].chars().count() + 1))
    })
}

/// Resolves an assertion wait budget, applying the optional `CI_EXPECT_TIMEOUT`
/// millisecond floor for waits of at least 500ms while leaving short negative
/// contract waits and local defaults untouched.
pub fn effective_timeout(timeout_ms: u64) -> Duration {
    let env_value = std::env::var(EXPECT_TIMEOUT_ENV).ok();
    Duration::from_millis(resolve_timeout_ms(timeout_ms, env_value.as_deref()))
}

fn validate_timeout(timeout_ms: u64) -> Result<()> {
    if !(1..=MAX_TIMEOUT_MS).contains(&timeout_ms) {
        bail!("assertion timeout must be between 1 and {MAX_TIMEOUT_MS} milliseconds");
    }
    Ok(())
}

fn effective_timeout_ms(timeout_ms: u64) -> Result<u64> {
    validate_timeout(timeout_ms)?;
    Ok(effective_timeout(timeout_ms).as_millis() as u64)
}

fn resolve_timeout_ms(timeout_ms: u64, env_value: Option<&str>) -> u64 {
    if timeout_ms < MIN_SCALED_TIMEOUT_MS {
        return timeout_ms;
    }
    let Some(floor_ms) = env_value
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|&ms| ms > 0)
    else {
        return timeout_ms;
    };
    timeout_ms.max(floor_ms.min(MAX_TIMEOUT_MS))
}

fn validate_key(key: &str) -> Result<()> {
    let presses = tui_test::input::keys::token_to_presses(key, KeyAction::Down)?;
    // The framework treats unknown multi-character names as literal typing.
    // Our typed key action must represent one key; text belongs to Write.
    if presses.len() != 1 {
        bail!("expected one named key or character, got {key:?}; use write for text");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_timeout_ms_applies_ci_floor_without_slowing_short_contract_waits() {
        let cases = [
            (2_000, None, 2_000),
            (2_000, Some(""), 2_000),
            (2_000, Some("invalid"), 2_000),
            (2_000, Some("0"), 2_000),
            (2_000, Some("15000"), 15_000),
            (20_000, Some("15000"), 20_000),
            (3_000, Some("200000"), MAX_TIMEOUT_MS),
            // Short negative/expiry contract waits remain fast even in CI.
            (50, Some("15000"), 50),
            (100, Some("15000"), 100),
            (499, Some("15000"), 499),
            (500, Some("15000"), 15_000),
        ];
        for (requested, env_value, expected) in cases {
            assert_eq!(
                resolve_timeout_ms(requested, env_value),
                expected,
                "requested={requested}, env={env_value:?}"
            );
        }
    }
}
