//! Pixel output for replay screenshots and standalone images.
//!
//! Terminals with a graphics protocol get the image at full color. Without
//! one the viewer keeps the file path and defers to the operating system's
//! viewer: half-block cells turn a UI screenshot into noise, so they are not
//! offered as a preview.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use anyhow::{Context, Result};
use ratatui::Frame;
use ratatui::layout::{Rect, Size};
use ratatui_image::picker::{Picker, ProtocolType};
use serde::Deserialize;
use serde_json::Value;
use teshi_core::gherkin::BddProject;
use teshi_engine::replay_evidence::{ReplayRunScenarioSummary, ReplayRunSummary};

mod inline;
mod pipeline;
mod viewport;
#[cfg(windows)]
mod windows_probe;

pub use inline::{InlineImages, InlineState};
use pipeline::{Encoded, Prepared, Request, Worker};
use viewport::Viewport;
pub use viewport::{SourceRegion, ViewAction, ViewState};

/// What this terminal can draw.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum GraphicsSupport {
    /// No pixel protocol; the panel offers an external viewer instead.
    #[default]
    None,
    /// Real pixels through the named terminal protocol.
    Pixels(ProtocolType),
}

impl GraphicsSupport {
    /// Whether a protocol can draw the capture inside the panel.
    pub fn is_pixels(&self) -> bool {
        matches!(self, Self::Pixels(_))
    }

    /// Short protocol name for status messages.
    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Pixels(ProtocolType::Kitty) => "kitty",
            Self::Pixels(ProtocolType::Sixel) => "sixel",
            Self::Pixels(ProtocolType::Iterm2) => "iTerm2",
            Self::Pixels(ProtocolType::Halfblocks) => "half-blocks",
        }
    }
}

/// Whether the launch conditions rule out terminal graphics.
///
/// Images are off for redirected output, for `NO_COLOR`, and for the BDD
/// harness: probing a pseudo terminal stalls the launch for the query timeout
/// and any late reply reaches the recorded screen as keystrokes.
fn env_disables_images(env: &dyn Fn(&str) -> Option<String>, stdout_is_terminal: bool) -> bool {
    if env("TESHI_NO_IMAGE").is_some() || env("TESHI_TUI_RUNNER").is_some() {
        return true;
    }
    if env("NO_COLOR").is_some() || env("TERM").as_deref() == Some("dumb") {
        return true;
    }
    !stdout_is_terminal
}

/// Result of the one-time terminal graphics detection.
pub struct Detection {
    /// Picker, present only when the terminal can draw pixels.
    pub picker: Option<Picker>,
    /// What the terminal can draw.
    pub support: GraphicsSupport,
    /// Why images are off, or which override forced the protocol.
    pub detail: String,
}

impl Detection {
    fn unavailable(detail: impl Into<String>) -> Self {
        Self {
            picker: None,
            support: GraphicsSupport::None,
            detail: detail.into(),
        }
    }

    /// Builds a picker for a protocol known ahead of time.
    fn forced(protocol: ProtocolType, detail: impl Into<String>) -> Self {
        let mut picker = Picker::from_fontsize(cell_size());
        picker.set_protocol_type(protocol);
        Self {
            picker: Some(picker),
            support: GraphicsSupport::Pixels(protocol),
            detail: detail.into(),
        }
    }
}

/// Cell size in pixels, from the terminal's window metrics when reported.
fn cell_size() -> (u16, u16) {
    crossterm::terminal::window_size()
        .ok()
        .and_then(|size| {
            (size.columns > 0 && size.rows > 0 && size.width > 0 && size.height > 0).then(|| {
                (
                    (size.width / size.columns).max(1),
                    (size.height / size.rows).max(1),
                )
            })
        })
        .unwrap_or((10, 20))
}

/// Protocol named by `TESHI_IMAGE_PROTOCOL`; `Ok(None)` disables images.
///
/// Half-blocks are accepted as a spelling of "off": a UI screenshot drawn in
/// half-block cells reads as noise, so the panel offers the system viewer.
fn override_protocol(value: &str) -> Result<Option<ProtocolType>, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "kitty" => Ok(Some(ProtocolType::Kitty)),
        "sixel" => Ok(Some(ProtocolType::Sixel)),
        "iterm2" => Ok(Some(ProtocolType::Iterm2)),
        "none" | "halfblocks" => Ok(None),
        other => Err(format!("TESHI_IMAGE_PROTOCOL={other} is unknown")),
    }
}

/// Protocol a terminal is known to support, from the markers it exports.
///
/// This is the fallback when the runtime query gets no usable answer: some
/// ConPTY versions and SSH clients cannot answer it, yet still draw images.
fn protocol_from_env(env: &dyn Fn(&str) -> Option<String>) -> Option<(ProtocolType, &'static str)> {
    let term = env("TERM").unwrap_or_default().to_ascii_lowercase();
    let program = env("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();

    if env("KITTY_WINDOW_ID").is_some() || term.contains("kitty") || program == "ghostty" {
        return Some((ProtocolType::Kitty, "kitty terminal markers"));
    }
    if program == "iterm.app" || program == "wezterm" || env("WEZTERM_PANE").is_some() {
        return Some((ProtocolType::Iterm2, "iTerm2 terminal markers"));
    }
    // WT_SESSION exists in older Windows Terminal versions too. Only the
    // console's device attributes establish Sixel support.
    if ["sixel", "mlterm", "foot", "contour", "rio"]
        .iter()
        .any(|name| term.contains(name))
    {
        return Some((ProtocolType::Sixel, "the terminal name implies sixel"));
    }
    None
}

/// Detects the terminal's pixel protocol, unless an override decides it.
///
/// The automatic probe must run after the alternate screen is entered and
/// before anything else reads stdin, because it consumes the terminal's reply.
pub fn init() -> Detection {
    let env = |key: &str| std::env::var(key).ok();

    if let Some(requested) = env("TESHI_IMAGE_PROTOCOL") {
        return match override_protocol(&requested) {
            Ok(Some(protocol)) => {
                let mut detail = format!("TESHI_IMAGE_PROTOCOL={requested}");
                if cfg!(windows) && env("ZELLIJ").is_some() {
                    detail.push_str("; Windows Zellij may filter pixel output; use direct Windows Terminal or open externally");
                }
                Detection::forced(protocol, detail)
            }
            Ok(None) => Detection::unavailable(format!("TESHI_IMAGE_PROTOCOL={requested}")),
            Err(message) => Detection::unavailable(message),
        };
    }
    if env_disables_images(&env, std::io::stdout().is_terminal()) {
        let reason = if env("TESHI_NO_IMAGE").is_some() {
            "TESHI_NO_IMAGE is set"
        } else if env("TESHI_TUI_RUNNER").is_some() {
            "the BDD harness sets TESHI_TUI_RUNNER"
        } else if env("NO_COLOR").is_some() {
            "NO_COLOR is set"
        } else if env("TERM").as_deref() == Some("dumb") {
            "TERM=dumb"
        } else {
            "stdout is not a terminal"
        };
        return Detection::unavailable(reason);
    }
    // The library's Windows query requires a cell-size reply and can leave
    // its stdin reader running after timeout. Use a bounded console probe
    // before the application's input reader starts instead.
    #[cfg(windows)]
    return windows_probe::detect(&env);

    #[cfg(not(windows))]
    detect_stdio(&env)
}

#[cfg(not(windows))]
fn detect_stdio(env: &dyn Fn(&str) -> Option<String>) -> Detection {
    let probed = Picker::from_query_stdio();
    if let Ok(picker) = &probed
        && picker.protocol_type() != ProtocolType::Halfblocks
    {
        return Detection {
            picker: Some(picker.clone()),
            support: GraphicsSupport::Pixels(picker.protocol_type()),
            detail: String::new(),
        };
    }
    let reason = match &probed {
        Ok(_) => "the terminal answered without a graphics protocol".to_string(),
        Err(error) => {
            tracing::debug!(%error, "terminal graphics query failed");
            format!("the graphics query failed: {error}")
        }
    };
    match protocol_from_env(env) {
        Some((protocol, marker)) => {
            Detection::forced(protocol, format!("{reason}; assumed {marker}"))
        }
        None => Detection::unavailable(reason),
    }
}

/// One image the viewer can show: a captured step of the selected scenario,
/// or a standalone file opened from the chat, the composer, or a requirement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenshotRef {
    /// Run directory that owns the file.
    pub run_id: String,
    /// File name inside the run directory.
    pub file: String,
    /// Scenario the step belongs to, when the runner recorded one.
    pub scenario: String,
    /// Step text recorded with the capture.
    pub step_text: String,
    /// Source step line, when recorded.
    pub step_line: Option<u64>,
    /// RFC 3339 capture time.
    pub captured_at: String,
    /// `passed` or `failed` for the step that produced the capture.
    pub status: String,
    /// Standalone image file; `None` for replay captures.
    ///
    /// Chat and requirement images belong to no run, so they resolve to this
    /// path instead of a file inside the replay history.
    pub image_path: Option<PathBuf>,
}

impl ScreenshotRef {
    /// A standalone image file, named by its file name.
    pub fn image(path: PathBuf) -> Self {
        Self {
            file: path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
            image_path: Some(path),
            ..Self::default()
        }
    }
}

/// An encoded viewport prepared off the UI thread.
pub struct Rendered {
    /// Source dimensions in pixels.
    pub pixels: (u32, u32),
    /// Region sampled from the original image.
    pub region: SourceRegion,
    prepared: Prepared,
    pending_area: Option<Rect>,
    painted_area: Option<Rect>,
    next_tile: usize,
}

impl Rendered {
    /// Whether encoded pixel tiles still await incremental terminal output.
    pub fn is_drawing(&self) -> bool {
        matches!(self.prepared.encoded.as_ref(), Encoded::Pixels(tiles) if self.next_tile < tiles.len())
    }

    fn new(prepared: Prepared) -> Self {
        Self {
            pixels: prepared.pixels,
            region: prepared.region,
            prepared,
            pending_area: None,
            painted_area: None,
            next_tile: 0,
        }
    }

    fn write_pixels(&mut self, writer: &mut impl Write) -> io::Result<usize> {
        let Some(area) = self.pending_area.take() else {
            return Ok(0);
        };
        if self.painted_area != Some(area) {
            self.next_tile = 0;
        }
        let Encoded::Pixels(tiles) = self.prepared.encoded.as_ref() else {
            return Ok(0);
        };
        let mut bytes = 0;
        // Bound each frame's pixel output so input can be drained between
        // chunks. The worker has already split any oversized tile.
        while let Some(tile) = tiles.get(self.next_tile) {
            let prefix = format!("\x1b7\x1b[{};{}H", area.y + tile.y + 1, area.x + tile.x + 1);
            let wire_bytes = prefix.len() + tile.data.len() + 2;
            if bytes + wire_bytes > pipeline::OUTPUT_BUDGET {
                break;
            }
            writer.write_all(prefix.as_bytes())?;
            writer.write_all(tile.data.as_bytes())?;
            writer.write_all(b"\x1b8")?;
            bytes += wire_bytes;
            self.next_tile += 1;
        }
        if bytes > 0 {
            writer.flush()?;
            self.painted_area = Some(area);
        }
        Ok(bytes)
    }
}

/// Where the viewer was opened from.
///
/// The viewer always covers the whole terminal. The origin decides its
/// wording and whether closing hands the viewed capture back to the selected
/// Explore step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScreenshotOrigin {
    /// Opened from a MindMap node.
    #[default]
    MindMap,
    /// Opened from the Explore Steps pane or the Run Details pane.
    Explore,
    /// A standalone image clicked in the chat, the composer, or a requirement.
    Image,
}

/// Screenshot panel state owned by the app.
#[derive(Default)]
pub struct ScreenshotPanel {
    /// Protocol picker; present only when the terminal can draw pixels.
    pub picker: Option<Picker>,
    /// What the terminal can draw, decided once at startup.
    pub support: GraphicsSupport,
    /// Why images are off, or which override forced the protocol.
    pub support_detail: String,
    /// Tab the viewer belongs to.
    pub origin: ScreenshotOrigin,
    /// Whether the viewer overlay is open.
    pub visible: bool,
    /// Captures of the selected scenario, in step order.
    pub refs: Vec<ScreenshotRef>,
    /// Selected capture index.
    pub index: usize,
    /// Decoded capture for the selected index.
    pub rendered: Option<Rendered>,
    /// Why the selected capture could not be shown.
    pub error: Option<String>,
    /// Whether a background request is still being prepared.
    pub loading: bool,
    /// Magnification and source-pixel center of the selected capture.
    pub view: ViewState,
    /// Terminal cell rectangle occupied by the rendered image (or fallback text)
    /// on the latest frame. Clicks outside this rectangle dismiss the viewer.
    pub content_rect: Option<Rect>,
    worker: Option<Worker>,
    source: Option<(PathBuf, ScreenshotRef)>,
    requested: Option<(Viewport, ViewState)>,
    last_viewport: Option<Viewport>,
    generation: u64,
    dimensions: Option<(u32, u32)>,
    preview_diagnostics: Option<(
        teshi_core::diagnostics::Operation,
        teshi_core::diagnostics::Id,
    )>,
    pixel_screen_size: Option<ratatui::layout::Size>,
}

impl ScreenshotPanel {
    /// Selects a capture without reading or decoding it on the input thread.
    pub fn select(&mut self, project: &Path, shot: ScreenshotRef) {
        self.cancel();
        self.source = Some((project.to_path_buf(), shot));
        self.preview_diagnostics = None;
        self.view = ViewState::default();
        self.dimensions = None;
        self.loading = self.picker.is_some();
    }

    pub(crate) fn trace_preview(
        &mut self,
        operation: teshi_core::diagnostics::Operation,
        attachment_id: teshi_core::diagnostics::Id,
    ) {
        operation.record(
            "tui",
            "preview_open",
            "requested",
            serde_json::json!({"attachment_id":attachment_id}),
        );
        if self.picker.is_some() {
            self.preview_diagnostics = Some((operation, attachment_id));
        } else {
            operation.record("tui", "preview", "unavailable", serde_json::json!({
                "attachment_id":attachment_id, "error_code":"terminal_image_protocol_unavailable",
            }));
        }
    }

    /// Cancels queued work and invalidates any result still being decoded.
    pub fn cancel(&mut self) {
        if let Some(worker) = &self.worker {
            self.generation = worker.cancel();
        }
        self.requested = None;
        self.rendered = None;
        self.error = None;
        self.loading = false;
    }

    /// Closes the viewer promptly, leaving pixel cleanup to the next frame.
    pub fn close(&mut self) {
        self.visible = false;
        self.content_rect = None;
        self.cancel();
        self.source = None;
        self.preview_diagnostics = None;
    }

    /// Updates zoom or pan, cancelling superseded background requests.
    pub fn change_view(&mut self, action: ViewAction) {
        let viewport = self
            .last_viewport
            .unwrap_or_else(|| Viewport::new(Size::new(80, 24), (10, 20)));
        if self.view.apply(action, self.dimensions, viewport) {
            self.cancel();
            self.loading = self.picker.is_some();
        }
    }

    /// Queues at most one latest viewport request; this performs no image I/O.
    pub fn request_viewport(&mut self, area: Rect) {
        if !self.visible || area.is_empty() {
            return;
        }
        let (Some(picker), Some((project, shot))) = (self.picker.as_ref(), self.source.as_ref())
        else {
            return;
        };
        let viewport = Viewport::new(Size::new(area.width, area.height), picker.font_size());
        self.last_viewport = Some(viewport);
        if self.requested == Some((viewport, self.view)) {
            return;
        }
        self.requested = Some((viewport, self.view));
        let request = Request {
            project: project.clone(),
            shot: shot.clone(),
            picker: picker.clone(),
            view: self.view,
            viewport,
            prefetch: self.neighbors(),
            speculative: false,
        };
        if self.worker.is_none() {
            match Worker::start() {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    self.error = Some(error.to_string());
                    self.loading = false;
                    return;
                }
            }
        }
        if let Some(worker) = &self.worker {
            self.generation = worker.submit(request);
            self.rendered = None;
            self.error = None;
            self.loading = true;
        }
    }

    /// Captures that `j` / `k` reach next, which navigation wraps around to.
    fn neighbors(&self) -> Vec<ScreenshotRef> {
        let total = self.refs.len();
        if total < 2 {
            return Vec::new();
        }
        let next = (self.index + 1) % total;
        let previous = (self.index + total - 1) % total;
        let mut indices = vec![next];
        if previous != next {
            indices.push(previous);
        }
        indices
            .into_iter()
            .filter_map(|index| self.refs.get(index).cloned())
            .collect()
    }

    /// Whether pending pixel tiles still need prompt 4ms loop iterations.
    pub fn has_pending_tiles(&self) -> bool {
        self.visible && self.rendered.as_ref().is_some_and(Rendered::is_drawing)
    }

    /// Whether a background viewport decode is currently running.
    pub fn has_pending_loading(&self) -> bool {
        self.visible && self.loading
    }

    /// Whether a background result or pending pixel tiles still need event
    /// loop iterations, so the loop should not idle between them.
    #[allow(dead_code)]
    pub fn is_busy(&self) -> bool {
        self.has_pending_loading() || self.has_pending_tiles()
    }

    /// Publishes only the current request's completion, without waiting for it.
    ///
    /// Returns `true` when the displayed screenshot state changed.
    pub fn poll(&mut self) -> bool {
        let Some((generation, result)) = self.worker.as_ref().and_then(Worker::poll) else {
            return false;
        };
        if generation != self.generation || !self.visible {
            return false;
        }
        self.loading = false;
        if let Some((op, attachment_id)) = self.preview_diagnostics.take() {
            op.record(
                "tui",
                "preview",
                if result.is_ok() { "ok" } else { "failed" },
                serde_json::json!({
                    "attachment_id":attachment_id,
                    "error_code":result.is_err().then_some("preview_prepare_failed"),
                }),
            );
        }
        match result {
            Ok(prepared) => {
                tracing::debug!(
                    elapsed_ms = prepared.elapsed.as_millis(),
                    cache_hit = prepared.cache_hit,
                    width = prepared.pixels.0,
                    height = prepared.pixels.1,
                    "screenshot viewport prepared"
                );
                self.dimensions = Some(prepared.pixels);
                self.rendered = Some(Rendered::new(prepared));
            }
            Err(error) => self.error = Some(error),
        }
        true
    }

    /// Erases stale terminal pixels when closing, replacing, or resizing a capture.
    ///
    /// Returns `true` when the whole terminal was cleared, which also erases
    /// any other pixel layer drawn on screen.
    ///
    /// # Errors
    /// Returns errors from querying or clearing the terminal.
    pub fn prepare_frame<B: ratatui::backend::Backend>(
        &mut self,
        terminal: &mut ratatui::Terminal<B>,
    ) -> io::Result<bool> {
        let mut cleared = false;
        if let Some(previous_size) = self.pixel_screen_size {
            let resized = terminal.size()? != previous_size;
            let replaced = self
                .rendered
                .as_ref()
                .is_none_or(|image| image.painted_area.is_none());
            if !self.visible || replaced || resized {
                terminal.clear()?;
                cleared = true;
                self.pixel_screen_size = None;
                if let Some(image) = self.rendered.as_mut() {
                    image.painted_area = None;
                }
            }
        }
        if let Some(image) = self.rendered.as_mut() {
            image.pending_area = None;
        }
        Ok(cleared)
    }

    /// Writes pixel payloads after Ratatui has flushed the cleared image region.
    ///
    /// # Errors
    /// Returns errors from writing the encoded image or querying terminal size.
    pub fn finish_frame<W: Write>(
        &mut self,
        terminal: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<W>>,
    ) -> io::Result<()> {
        if self.visible
            && let Some(image) = self.rendered.as_mut()
            && image.write_pixels(terminal.backend_mut())? > 0
        {
            self.pixel_screen_size = Some(terminal.size()?);
        }
        Ok(())
    }
}

/// One scenario with saved captures, taken from the newest run that has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureEntry {
    /// Feature path relative to the project, with forward slashes.
    pub feature: String,
    /// Scenario name resolved from the run or from the recording step line.
    pub scenario: String,
    /// Captures in that run.
    pub count: usize,
    /// Captures per recorded step text, in step order.
    pub step_counts: Vec<(String, usize)>,
    /// Start time of the run the captures came from.
    pub started_at: String,
}

impl CaptureEntry {
    /// Captures recorded for one step, `0` when it has none.
    pub fn step_captures(&self, step_text: &str) -> usize {
        self.step_counts
            .iter()
            .find(|(text, _)| text == step_text)
            .map_or(0, |(_, count)| *count)
    }
}

/// Directory holding one project's replay history.
fn history_root(project: &Path) -> PathBuf {
    project.join(".teshi/logs/replay-screenshots")
}

/// Lightweight snapshot of parsed feature scenarios used off-thread to resolve
/// captures that recorded a `step_line` without a scenario name.
pub(crate) type FeatureLineMap = Vec<(String, Vec<(u64, String)>)>;

/// Extracts `(relative_feature_path, [(scenario_line, scenario_name)])` from a project.
pub(crate) fn build_feature_line_map(project: &BddProject) -> FeatureLineMap {
    project
        .features
        .iter()
        .map(|feature| {
            let rel = relative_feature_path(&project.root_dir, &feature.file_path);
            let mut scenarios: Vec<(u64, String)> = feature
                .all_scenarios()
                .into_iter()
                .map(|scenario| (scenario.line_number as u64, scenario.name.clone()))
                .collect();
            scenarios.sort_by_key(|(line, _)| *line);
            (rel, scenarios)
        })
        .collect()
}

/// Resolves the scenario containing `line` from a [`FeatureLineMap`].
fn scenario_at_line_map(lines: &FeatureLineMap, feature: &str, line: Option<u64>) -> String {
    let Some(line) = line else {
        return String::new();
    };
    let Some((_, scenarios)) = lines.iter().find(|(path, _)| path == feature) else {
        return String::new();
    };
    scenarios
        .iter()
        .rev()
        .find(|(scenario_line, _)| *scenario_line <= line)
        .map(|(_, name)| name.clone())
        .unwrap_or_default()
}

/// Metadata stamp identifying a run directory's `run.json` and `summary.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunFileStamp {
    run_modified: Option<SystemTime>,
    run_len: u64,
    summary_modified: Option<SystemTime>,
    summary_len: u64,
}

impl RunFileStamp {
    fn capture(dir: &Path) -> Option<Self> {
        let run_meta = std::fs::metadata(dir.join("run.json")).ok()?;
        let summary_meta = std::fs::metadata(dir.join("summary.json")).ok();
        Some(Self {
            run_modified: run_meta.modified().ok(),
            run_len: run_meta.len(),
            summary_modified: summary_meta.as_ref().and_then(|meta| meta.modified().ok()),
            summary_len: summary_meta.as_ref().map_or(0, std::fs::Metadata::len),
        })
    }

    fn summary_is_fresh(&self) -> bool {
        if self.summary_len == 0 {
            return false;
        }
        match (self.summary_modified, self.run_modified) {
            (Some(sum_t), Some(run_t)) => sum_t >= run_t,
            (Some(_), None) => true,
            _ => false,
        }
    }
}

/// Typed subset of `run.json` used when `summary.json` is absent or stale.
/// Avoids building a full `serde_json::Value` DOM or cloning the events array.
#[derive(Deserialize)]
struct RawRunManifest {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    id: String,
    #[serde(default)]
    started_at: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    events: Vec<RawRunEvent>,
}

#[derive(Deserialize)]
struct RawRunEvent {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    case_id: String,
    #[serde(default)]
    feature: String,
    #[serde(default)]
    scenario: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    step_line: Option<u64>,
    #[serde(default)]
    step_text: String,
    #[serde(default)]
    capture_status: String,
}

fn summarize_raw_manifest(id: String, manifest: RawRunManifest) -> Option<ReplayRunSummary> {
    if manifest.schema_version < 2 {
        return None;
    }
    let mut features_by_case: HashMap<&str, (&str, &str, Option<u64>)> = HashMap::new();
    for event in &manifest.events {
        if !matches!(event.kind.as_str(), "step_screenshot" | "planned_step") {
            continue;
        }
        if event.case_id.is_empty() || event.feature.is_empty() {
            continue;
        }
        features_by_case.entry(&event.case_id).or_insert((
            &event.feature,
            &event.scenario,
            event.step_line,
        ));
    }

    let mut entries: HashMap<(String, String, Option<u64>), ReplayRunScenarioSummary> =
        HashMap::new();
    for event in &manifest.events {
        match event.kind.as_str() {
            "start_case" => {
                let mut feature = event.feature.as_str();
                let mut scenario = event.name.as_str();
                let mut step_line = None;
                if let Some((known_feature, known_scenario, known_line)) =
                    (!event.case_id.is_empty())
                        .then(|| features_by_case.get(event.case_id.as_str()).copied())
                        .flatten()
                {
                    if feature.is_empty() {
                        feature = known_feature;
                    }
                    if scenario.is_empty() {
                        scenario = known_scenario;
                        if scenario.is_empty() {
                            step_line = known_line;
                        }
                    }
                }
                if !scenario.is_empty() || (!feature.is_empty() && step_line.is_some()) {
                    let key = (feature.to_string(), scenario.to_string(), step_line);
                    entries
                        .entry(key)
                        .or_insert_with(|| ReplayRunScenarioSummary {
                            feature: feature.to_string(),
                            scenario: scenario.to_string(),
                            step_line,
                            capture_count: 0,
                            step_counts: Vec::new(),
                        });
                }
            }
            "step_screenshot" if event.capture_status == "available" => {
                if event.feature.is_empty() {
                    continue;
                }
                let step_line = if event.scenario.is_empty() {
                    event.step_line
                } else {
                    None
                };
                let key = (event.feature.clone(), event.scenario.clone(), step_line);
                let entry = entries
                    .entry(key)
                    .or_insert_with(|| ReplayRunScenarioSummary {
                        feature: event.feature.clone(),
                        scenario: event.scenario.clone(),
                        step_line,
                        capture_count: 0,
                        step_counts: Vec::new(),
                    });
                entry.capture_count += 1;
                let step = event.step_text.trim();
                if !step.is_empty() {
                    match entry.step_counts.iter_mut().find(|(text, _)| text == step) {
                        Some((_, count)) => *count += 1,
                        None => entry.step_counts.push((step.to_string(), 1)),
                    }
                }
            }
            _ => {}
        }
    }

    let mut scenarios: Vec<ReplayRunScenarioSummary> = entries.into_values().collect();
    scenarios.sort_by(|a, b| {
        a.feature
            .cmp(&b.feature)
            .then_with(|| a.scenario.cmp(&b.scenario))
            .then_with(|| a.step_line.cmp(&b.step_line))
    });
    Some(ReplayRunSummary {
        schema_version: manifest.schema_version,
        id: if manifest.id.is_empty() {
            id
        } else {
            manifest.id
        },
        started_at: manifest.started_at,
        status: manifest.status,
        scenarios,
    })
}

fn load_run_summary(dir: &Path, run_id: &str, stamp: RunFileStamp) -> Option<ReplayRunSummary> {
    if stamp.summary_is_fresh()
        && let Ok(bytes) = std::fs::read(dir.join("summary.json"))
        && let Ok(summary) = serde_json::from_slice::<ReplayRunSummary>(&bytes)
    {
        return (summary.schema_version >= 2).then_some(summary);
    }
    let bytes = std::fs::read(dir.join("run.json")).ok()?;
    let manifest = serde_json::from_slice::<RawRunManifest>(&bytes).ok()?;
    summarize_raw_manifest(run_id.to_string(), manifest)
}

/// Inverted index mapping scenario names to `(normalized_feature, run_id)` pairs
/// (newest first), plus overflow run IDs beyond the eager indexing cap so older
/// history remains reachable on demand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScenarioRunIndex {
    by_scenario: HashMap<String, Vec<(String, String)>>,
    overflow_runs: Vec<String>,
}

impl ScenarioRunIndex {
    /// Returns newest-first candidate run IDs matching `(feature, scenario)`.
    ///
    /// Feature matching mirrors `run_history::feature_matches` (exact,
    /// case-insensitive on Windows, suffix path, and featureless `start_case`).
    /// Runs older than the eager indexing window are appended at the tail so
    /// long project histories are never silently truncated.
    pub(crate) fn candidates_for(&self, feature: &str, scenario: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        if let Some(entries) = self.by_scenario.get(scenario) {
            for (recorded, run_id) in entries {
                let matches = recorded.is_empty()
                    || feature.is_empty()
                    || teshi_engine::path_util::logical_keys_match(recorded, feature)
                    || teshi_engine::path_util::logical_key_ends_with(recorded, feature);
                if matches && seen.insert(run_id.as_str()) {
                    out.push(run_id.clone());
                }
            }
        }
        for run_id in &self.overflow_runs {
            if seen.insert(run_id.as_str()) {
                out.push(run_id.clone());
            }
        }
        out
    }

    /// Clears all indexed entries and overflow runs.
    pub(crate) fn clear(&mut self) {
        self.by_scenario.clear();
        self.overflow_runs.clear();
    }
}

/// Output produced by one incremental scan of `.teshi/logs/replay-screenshots`.
#[derive(Debug, Clone, Default)]
pub(crate) struct HistoryIndexSnapshot {
    pub(crate) capture_index: CaptureIndex,
    /// Inverted index mapping scenarios to newest-first candidate run IDs.
    pub(crate) scenario_runs: ScenarioRunIndex,
    /// Ordered list of run IDs scanned in this snapshot (newest first).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) recent_runs: Vec<String>,
}

/// Incremental cache of run summaries keyed by `(run_id, file stamp)`.
#[derive(Default)]
struct HistoryIndexCache {
    entries: HashMap<String, (RunFileStamp, Option<ReplayRunSummary>)>,
}

impl HistoryIndexCache {
    /// Refreshes cached summaries, parsing only newly added or modified runs.
    ///
    /// Directories are sorted by `run.json` mtime before reading file contents:
    /// the newest `MAX_CAPTURE_RUNS` populate capture markers, the newest
    /// `MAX_INDEXED_RUNS` populate the inverted scenario index, and any older
    /// run IDs are preserved in `overflow_runs` so history is never lost.
    fn refresh(&mut self, root: &Path, line_map: &FeatureLineMap) -> HistoryIndexSnapshot {
        const MAX_CAPTURE_RUNS: usize = 50;
        const MAX_INDEXED_RUNS: usize = 200;
        const MAX_ENTRIES: usize = 500;

        let history_dir = history_root(root);
        let mut candidates: Vec<(String, PathBuf, RunFileStamp)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&history_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name == "legacy" {
                    continue;
                }
                let path = entry.path();
                let Some(stamp) = RunFileStamp::capture(&path) else {
                    continue;
                };
                candidates.push((name, path, stamp));
            }
        }
        // Sort BEFORE reading any JSON file bodies.
        candidates.sort_by(|a, b| {
            b.2.run_modified
                .cmp(&a.2.run_modified)
                .then_with(|| b.0.cmp(&a.0))
        });
        let overflow_runs: Vec<String> = if candidates.len() > MAX_INDEXED_RUNS {
            candidates
                .drain(MAX_INDEXED_RUNS..)
                .map(|(id, _, _)| id)
                .collect()
        } else {
            Vec::new()
        };

        let live_ids: HashSet<&str> = candidates.iter().map(|(id, _, _)| id.as_str()).collect();
        self.entries.retain(|id, _| live_ids.contains(id.as_str()));

        let mut runs: Vec<(&str, &ReplayRunSummary)> = Vec::new();
        for (run_id, path, stamp) in &candidates {
            let needs_reload = self
                .entries
                .get(run_id)
                .is_none_or(|(cached_stamp, _)| *cached_stamp != *stamp);
            if needs_reload {
                let summary = load_run_summary(path, run_id, *stamp);
                self.entries.insert(run_id.clone(), (*stamp, summary));
            }
        }
        for (run_id, _, _) in &candidates {
            if let Some((_, Some(summary))) = self.entries.get(run_id) {
                runs.push((run_id.as_str(), summary));
            }
        }
        // Preserve exact RFC3339 ordering when multiple runs share one mtime tick.
        runs.sort_by(|a, b| {
            b.1.started_at
                .cmp(&a.1.started_at)
                .then_with(|| b.0.cmp(a.0))
        });

        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut entries = Vec::new();
        let mut by_scenario: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut recent_runs = Vec::with_capacity(runs.len());

        for (run_idx, (run_id, run)) in runs.iter().enumerate() {
            recent_runs.push((*run_id).to_string());
            // Use ordered maps/sets so repeated refreshes yield identical `by_scenario` order.
            let mut per_scenario: BTreeMap<(String, String), ScenarioCaptures> = BTreeMap::new();
            let mut featureless_scenarios: BTreeSet<String> = BTreeSet::new();
            for item in &run.scenarios {
                let feature = normalize_feature(root, &item.feature);
                if feature.is_empty() {
                    if !item.scenario.is_empty() {
                        featureless_scenarios.insert(item.scenario.clone());
                    }
                    continue;
                }
                let scenario = if item.scenario.is_empty() {
                    scenario_at_line_map(line_map, &feature, item.step_line)
                } else {
                    item.scenario.clone()
                };
                if scenario.is_empty() && item.capture_count == 0 {
                    continue;
                }
                let captures = per_scenario.entry((feature, scenario)).or_default();
                captures.count += item.capture_count;
                for (step, count) in &item.step_counts {
                    match captures.steps.iter_mut().find(|(text, _)| text == step) {
                        Some((_, existing)) => *existing += count,
                        None => captures.steps.push((step.clone(), *count)),
                    }
                }
            }
            for scenario in featureless_scenarios {
                by_scenario
                    .entry(scenario)
                    .or_default()
                    .push((String::new(), (*run_id).to_string()));
            }
            for ((feature, scenario), captures) in per_scenario {
                if !scenario.is_empty() {
                    by_scenario
                        .entry(scenario.clone())
                        .or_default()
                        .push((feature.clone(), (*run_id).to_string()));
                }
                if run_idx < MAX_CAPTURE_RUNS
                    && entries.len() < MAX_ENTRIES
                    && seen.insert((feature.clone(), scenario.clone()))
                {
                    entries.push(CaptureEntry {
                        feature,
                        scenario,
                        count: captures.count,
                        step_counts: captures.steps,
                        started_at: run.started_at.clone(),
                    });
                }
            }
        }
        entries.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        HistoryIndexSnapshot {
            capture_index: CaptureIndex { entries },
            scenario_runs: ScenarioRunIndex {
                by_scenario,
                overflow_runs,
            },
            recent_runs,
        }
    }
}

/// Request sent to the background replay-history indexer.
struct IndexRequest {
    root: PathBuf,
    line_map: FeatureLineMap,
}

/// Synchronized request/in-flight/result state for [`HistoryIndexWorker`].
#[derive(Default)]
struct WorkerState {
    latest_req: Option<IndexRequest>,
    in_flight: bool,
    latest_res: Option<HistoryIndexSnapshot>,
}

/// Background worker maintaining an incremental [`HistoryIndexCache`].
///
/// Tab switches enqueue a refresh and return immediately so the UI thread never
/// stalls on reading or parsing replay manifests.
pub(crate) struct HistoryIndexWorker {
    state: Arc<Mutex<WorkerState>>,
    wake_tx: mpsc::SyncSender<()>,
}

impl HistoryIndexWorker {
    /// Spawns a lightweight background worker thread scoped to one project lifetime.
    pub(crate) fn new() -> Option<Self> {
        let state = Arc::new(Mutex::new(WorkerState::default()));
        let (wake_tx, wake_rx) = mpsc::sync_channel::<()>(1);

        let worker_state = Arc::clone(&state);
        std::thread::Builder::new()
            .name("history-index".into())
            .spawn(move || {
                let mut cache = HistoryIndexCache::default();
                let mut current_root: Option<PathBuf> = None;
                while wake_rx.recv().is_ok() {
                    loop {
                        let req = {
                            let Ok(mut slot) = worker_state.lock() else {
                                return;
                            };
                            if let Some(req) = slot.latest_req.take() {
                                slot.in_flight = true;
                                req
                            } else {
                                slot.in_flight = false;
                                break;
                            }
                        };
                        if current_root.as_deref() != Some(req.root.as_path()) {
                            cache.entries.clear();
                            current_root = Some(req.root.clone());
                        }
                        let snapshot = cache.refresh(&req.root, &req.line_map);
                        if let Ok(mut slot) = worker_state.lock() {
                            slot.latest_res = Some(snapshot);
                            if slot.latest_req.is_none() {
                                slot.in_flight = false;
                                break;
                            }
                        } else {
                            return;
                        }
                    }
                }
                if let Ok(mut slot) = worker_state.lock() {
                    slot.in_flight = false;
                }
            })
            .ok()?;
        Some(Self { state, wake_tx })
    }

    /// True while a refresh request is queued, running, or has an unread snapshot.
    pub(crate) fn is_loading(&self) -> bool {
        self.state.lock().is_ok_and(|slot| {
            slot.latest_req.is_some() || slot.in_flight || slot.latest_res.is_some()
        })
    }

    /// Enqueues an asynchronous refresh without blocking the UI thread.
    /// Burst requests coalesce into the single latest request slot.
    pub(crate) fn request_refresh(&self, root: PathBuf, line_map: FeatureLineMap) {
        if let Ok(mut slot) = self.state.lock() {
            slot.latest_req = Some(IndexRequest { root, line_map });
        }
        let _ = self.wake_tx.try_send(());
    }

    /// Returns the newest finished snapshot, if any.
    pub(crate) fn poll(&self) -> Option<HistoryIndexSnapshot> {
        self.state.lock().ok()?.latest_res.take()
    }
}

/// The parts of a run manifest that describe captures (used by `screenshots_for`).
struct Manifest {
    id: String,
    events: Vec<Value>,
}

/// Newest manifests first, bounded by `max` (sorted and truncated before parsing).
fn manifests(project: &Path, max: usize) -> Vec<Manifest> {
    let root = history_root(project);
    let mut candidates: Vec<(String, PathBuf, Option<SystemTime>)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "legacy" {
                continue;
            }
            let path = entry.path().join("run.json");
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            candidates.push((name, path, meta.modified().ok()));
        }
    }
    candidates.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
    candidates.truncate(max);

    let mut runs = Vec::new();
    for (id, path, _) in candidates {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        if value["schema_version"].as_u64().unwrap_or(0) < 2 {
            continue;
        }
        let started_at = value["started_at"].as_str().unwrap_or_default().to_string();
        let events = match value.get_mut("events").and_then(Value::as_array_mut) {
            Some(arr) => std::mem::take(arr),
            None => Vec::new(),
        };
        runs.push((started_at, Manifest { id, events }));
    }
    runs.sort_by(|a, b| b.0.cmp(&a.0));
    runs.into_iter().map(|(_, run)| run).collect()
}

/// Captures of one run that belong to `feature` and, when known, `scenario`.
fn run_screenshots(
    root: &Path,
    run_id: &str,
    events: &[Value],
    feature: &str,
    scenario: Option<&str>,
) -> Vec<ScreenshotRef> {
    events
        .iter()
        .filter_map(|event| {
            if event["type"] != "step_screenshot" || event["capture_status"] != "available" {
                return None;
            }
            let file = event["screenshot_file"].as_str()?.to_string();
            let recorded = normalize_feature(root, event["feature"].as_str().unwrap_or_default());
            if !recorded.is_empty()
                && !teshi_engine::path_util::logical_keys_match(&recorded, feature)
                && !teshi_engine::path_util::logical_key_ends_with(&recorded, feature)
            {
                return None;
            }
            let recorded_scenario = event["scenario"].as_str().unwrap_or_default();
            if let Some(wanted) = scenario
                && !recorded_scenario.is_empty()
                && recorded_scenario != wanted
            {
                return None;
            }
            Some(ScreenshotRef {
                run_id: run_id.to_string(),
                file,
                scenario: recorded_scenario.to_string(),
                step_text: event["step_text"].as_str().unwrap_or_default().to_string(),
                step_line: event["step_line"].as_u64(),
                captured_at: event["captured_at"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                status: event["status"].as_str().unwrap_or("unknown").to_string(),
                image_path: None,
            })
        })
        .collect()
}

/// Captures of the newest run that recorded any for `feature`/`scenario`.
///
/// Explore reads runs through `run_history`; this stays for the Windows
/// graphics probe and the capture-resolution tests.
#[allow(dead_code)]
pub fn screenshots_for(
    project: &Path,
    feature: &str,
    scenario: Option<&str>,
) -> Vec<ScreenshotRef> {
    /// Older runs are searched only when newer ones hold no capture.
    const MAX_RUNS: usize = 50;

    for run in manifests(project, MAX_RUNS) {
        let shots = run_screenshots(project, &run.id, &run.events, feature, scenario);
        if !shots.is_empty() {
            return shots;
        }
    }
    Vec::new()
}

/// Which scenarios each newest run contains, and how many captures it made.
///
/// The newest run that recorded a scenario decides its marker: a run with no
/// captures clears the marker instead of leaving an older run's count behind.
#[derive(Debug, Clone, Default)]
pub struct CaptureIndex {
    /// Scenarios reached by their newest run, newest run first.
    pub entries: Vec<CaptureEntry>,
}

impl CaptureIndex {
    /// Scans the project's replay history synchronously using lightweight summaries.
    ///
    /// Reading run summaries is bounded and avoids parsing full event logs when
    /// `summary.json` is present. Interactive tab switches use [`HistoryIndexWorker`]
    /// so even cold scans never block the UI thread.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn scan(project: &BddProject) -> Self {
        let mut cache = HistoryIndexCache::default();
        let line_map = build_feature_line_map(project);
        cache.refresh(&project.root_dir, &line_map).capture_index
    }
}

/// Capture totals of one scenario while a run is being scanned.
#[derive(Default)]
struct ScenarioCaptures {
    count: usize,
    steps: Vec<(String, usize)>,
}

/// Project-relative feature path from whatever the runner recorded.
///
/// Runners sometimes record an absolute path, including the Windows
/// extended-length prefix; both forms must line up with the parsed project.
pub(crate) fn normalize_feature(root: &Path, recorded: &str) -> String {
    teshi_engine::path_util::recorded_relative(root, recorded)
}

/// Feature path as runners record it: project-relative with forward slashes.
pub(crate) fn relative_feature_path(root: &Path, path: &Path) -> String {
    teshi_engine::path_util::display_relative(root, path)
}

// Only the Windows probe's tests drive a real capture pipeline.
#[cfg(all(test, windows))]
fn load(picker: &Picker, project: &Path, shot: &ScreenshotRef, size: Size) -> Result<Rendered> {
    let request = Request {
        project: project.into(),
        shot: shot.clone(),
        picker: picker.clone(),
        viewport: Viewport::new(size, picker.font_size()),
        view: ViewState::default(),
        prefetch: Vec::new(),
        speculative: false,
    };
    pipeline::Engine::default()
        .prepare(&request, &|| false)
        .map(Rendered::new)
}

/// Read one saved capture, refusing names or paths outside its run.
fn capture_bytes(project: &Path, shot: &ScreenshotRef) -> Result<Vec<u8>> {
    const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
    let path = checked_capture_path(project, shot)?;
    let file = std::fs::File::open(&path)?;
    anyhow::ensure!(
        file.metadata()?.len() <= MAX_FILE_BYTES,
        "image exceeds the 64 MiB file limit; press o to open externally"
    );
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_FILE_BYTES,
        "image exceeds the 64 MiB file limit; press o to open externally"
    );
    Ok(bytes)
}

fn checked_capture_path(project: &Path, shot: &ScreenshotRef) -> Result<PathBuf> {
    // A standalone image was clicked by the user in the chat or a document,
    // so it is not confined to the replay history. The extension check keeps
    // the viewer from becoming a way to run other files.
    if let Some(path) = &shot.image_path {
        anyhow::ensure!(
            crate::chat_images::has_image_extension(path),
            "not an image file: {}",
            path.display()
        );
        return path
            .canonicalize()
            .with_context(|| format!("image is missing: {}", path.display()));
    }
    anyhow::ensure!(
        Path::new(&shot.file)
            .file_name()
            .and_then(|name| name.to_str())
            == Some(shot.file.as_str()),
        "invalid screenshot name"
    );
    let root = history_root(project)
        .canonicalize()
        .context("replay history unavailable")?;
    let parent = if shot.run_id == "legacy" {
        root.clone()
    } else {
        let parent = root
            .join(&shot.run_id)
            .canonicalize()
            .context("replay run unavailable")?;
        anyhow::ensure!(
            parent.parent() == Some(root.as_path()),
            "replay run escaped its history"
        );
        parent
    };
    let path = parent.join(&shot.file);
    let canonical = path
        .canonicalize()
        .with_context(|| format!("saved screenshot is missing: {}", path.display()))?;
    anyhow::ensure!(
        canonical.parent() == Some(parent.as_path()),
        "screenshot escaped its run"
    );
    Ok(canonical)
}

/// Path of a saved capture inside its run directory.
///
/// Legacy captures recorded before per-run directories live directly in the
/// history root. A standalone image is its own path.
pub fn capture_path(project: &Path, shot: &ScreenshotRef) -> PathBuf {
    if let Some(path) = &shot.image_path {
        return path.clone();
    }
    let root = project.join(".teshi/logs/replay-screenshots");
    if shot.run_id == "legacy" {
        return root.join(&shot.file);
    }
    root.join(&shot.run_id).join(&shot.file)
}

/// Hand a capture or standalone image to the operating system's viewer.
///
/// # Errors
/// Returns an error when a standalone file has no image extension, or when no
/// viewer could be started.
pub fn open_externally(project: &Path, shot: &ScreenshotRef) -> Result<()> {
    let path = capture_path(project, shot);
    // The system opener runs whatever it is given, including scripts and
    // programs, so a standalone file must at least look like an image.
    anyhow::ensure!(
        shot.image_path.is_none() || crate::chat_images::has_image_extension(&path),
        "not an image file: {}",
        path.display()
    );
    open_path_externally(&path)
}

/// Hand a file to the operating system's default opener.
pub(crate) fn open_path_externally(path: &Path) -> Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        // `start` treats a quoted argument as a window title, so pass an empty one.
        command.args(["/C", "start", ""]);
        command
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Sharing teshi's console lets cmd reset its input mode, which turns
        // key records into echoed text over the running UI. Give the launcher
        // its own console and no inherited std handles, so it cannot reach
        // teshi's console input handle at all.
        command
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    }
    command
        .arg(path)
        .spawn()
        .with_context(|| format!("cannot open {}", path.display()))?;
    Ok(())
}

/// Draw a capture inside `area`, keeping its aspect ratio, and return the
/// cell rectangle actually covered by the rendered image.
pub fn render(frame: &mut Frame<'_>, area: Rect, rendered: &mut Rendered) -> Option<Rect> {
    let cells = rendered.prepared.cells;
    if cells.width > area.width || cells.height > area.height {
        return None;
    }
    let placement = Rect::new(
        area.x + (area.width - cells.width) / 2,
        area.y + (area.height - cells.height) / 2,
        cells.width,
        cells.height,
    );
    match rendered.prepared.encoded.as_ref() {
        Encoded::Pixels(_) => {
            crate::ui::clear_to(frame, area, crate::theme::OVERLAY_BG);
            rendered.pending_area = Some(placement);
        }
        Encoded::Cells(protocol) => {
            frame.render_widget(ratatui_image::Image::new(protocol), placement)
        }
    }
    Some(placement)
}

#[cfg(test)]
pub(crate) fn test_rendered(
    image: image::RgbaImage,
    viewport_cells: Size,
    font_size: (u16, u16),
) -> Rendered {
    let mut picker = Picker::from_fontsize(font_size);
    picker.set_protocol_type(ProtocolType::Sixel);
    let prepared = pipeline::prepare_image(
        &image::DynamicImage::ImageRgba8(image),
        &picker,
        ViewState::default(),
        Viewport::new(viewport_cells, picker.font_size()),
        &|| false,
    )
    .unwrap();
    Rendered::new(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn terminal_markers_identify_a_protocol() {
        let only = |key: &'static str, value: &'static str| {
            move |name: &str| (name == key).then(|| value.to_string())
        };

        assert_eq!(
            protocol_from_env(&only("WT_SESSION", "x")).map(|(protocol, _)| protocol),
            None
        );
        assert_eq!(
            protocol_from_env(&only("KITTY_WINDOW_ID", "1")).map(|(protocol, _)| protocol),
            Some(ProtocolType::Kitty)
        );
        assert_eq!(
            protocol_from_env(&only("TERM_PROGRAM", "ghostty")).map(|(protocol, _)| protocol),
            Some(ProtocolType::Kitty)
        );
        assert_eq!(
            protocol_from_env(&only("TERM_PROGRAM", "iTerm.app")).map(|(protocol, _)| protocol),
            Some(ProtocolType::Iterm2)
        );
        assert_eq!(
            protocol_from_env(&only("TERM", "xterm-foot")).map(|(protocol, _)| protocol),
            Some(ProtocolType::Sixel)
        );
        assert!(protocol_from_env(&no_env).is_none());
    }

    #[test]
    fn override_protocol_names_a_protocol_or_disables_images() {
        assert_eq!(override_protocol("sixel"), Ok(Some(ProtocolType::Sixel)));
        assert_eq!(override_protocol(" Kitty "), Ok(Some(ProtocolType::Kitty)));
        assert_eq!(override_protocol("iterm2"), Ok(Some(ProtocolType::Iterm2)));
        assert_eq!(override_protocol("none"), Ok(None));
        assert_eq!(override_protocol("halfblocks"), Ok(None));
        assert!(override_protocol("svg").is_err());
    }

    #[test]
    fn redirected_output_disables_images() {
        assert!(env_disables_images(&no_env, false));
        assert!(!env_disables_images(&no_env, true));
    }

    #[test]
    fn harness_and_user_overrides_disable_images() {
        for key in ["TESHI_NO_IMAGE", "TESHI_TUI_RUNNER", "NO_COLOR"] {
            let env = move |name: &str| (name == key).then(|| "1".to_string());
            assert!(env_disables_images(&env, true), "{key} must disable images");
        }
        let dumb = |name: &str| (name == "TERM").then(|| "dumb".to_string());
        assert!(env_disables_images(&dumb, true));
    }

    fn fixture_rendered(picker: &Picker, image: image::RgbaImage, size: Size) -> Rendered {
        let prepared = pipeline::prepare_image(
            &image::DynamicImage::ImageRgba8(image),
            picker,
            ViewState::default(),
            Viewport::new(size, picker.font_size()),
            &|| false,
        )
        .unwrap();
        Rendered::new(prepared)
    }

    #[test]
    fn pixel_overlay_clears_existing_text_before_displaying_pixels() {
        use ratatui::widgets::Paragraph;

        let image = image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 40, 40, 255]));
        let mut picker = Picker::from_fontsize((10, 20));
        picker.set_protocol_type(ProtocolType::Sixel);
        let mut rendered = fixture_rendered(&picker, image, Size::new(8, 3));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(12, 6)).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(Paragraph::new("old text\nold text\nold text"), frame.area());
            })
            .unwrap();
        terminal
            .draw(|frame| {
                super::render(frame, Rect::new(0, 0, 8, 3), &mut rendered);
            })
            .unwrap();
        assert_eq!(
            terminal.backend().buffer()[(1, 0)].symbol(),
            " ",
            "image cells must erase the underlying text before pixel output"
        );
    }

    #[test]
    fn pixel_payload_follows_text_and_is_not_repeated_until_resized() {
        for protocol in [ProtocolType::Sixel, ProtocolType::Iterm2] {
            let image = image::RgbaImage::from_pixel(400, 200, image::Rgba([200, 40, 40, 255]));
            let mut picker = Picker::from_fontsize((10, 20));
            picker.set_protocol_type(protocol);
            let mut rendered = fixture_rendered(&picker, image, Size::new(8, 3));
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(12, 6)).unwrap();
            let draw = |terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
                        rendered: &mut Rendered,
                        area| {
                terminal
                    .draw(|frame| {
                        super::render(frame, area, rendered);
                        frame.render_widget(
                            ratatui::widgets::Paragraph::new("footer"),
                            Rect::new(0, 5, 12, 1),
                        );
                    })
                    .unwrap();
            };
            draw(&mut terminal, &mut rendered, Rect::new(1, 1, 8, 3));
            assert!(
                terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .all(|cell| !cell.symbol().contains('\x1b') && !cell.skip)
            );
            assert_eq!(terminal.backend().buffer()[(0, 5)].symbol(), "f");
            let mut output = b"text frame".to_vec();
            assert!(rendered.write_pixels(&mut output).unwrap() > 0);
            assert!(output.starts_with(b"text frame\x1b7\x1b[2;2H"));
            assert!(output.ends_with(b"\x1b8"));
            let first_len = output.len();
            draw(&mut terminal, &mut rendered, Rect::new(1, 1, 8, 3));
            assert_eq!(rendered.write_pixels(&mut output).unwrap(), 0);
            assert_eq!(
                output.len(),
                first_len,
                "idle frames must not resend the image"
            );
            rendered = fixture_rendered(
                &picker,
                image::RgbaImage::from_pixel(400, 200, image::Rgba([200, 40, 40, 255])),
                Size::new(6, 2),
            );
            draw(&mut terminal, &mut rendered, Rect::new(1, 1, 6, 2));
            assert!(rendered.write_pixels(&mut output).unwrap() > 0);
        }
    }

    #[test]
    fn pixel_layer_erases_stale_images_on_close_replace_and_resize() {
        for action in ["stable", "close", "replace", "resize"] {
            let image = image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 40, 40, 255]));
            let mut picker = Picker::from_fontsize((10, 20));
            picker.set_protocol_type(ProtocolType::Sixel);
            let mut rendered = fixture_rendered(&picker, image, Size::new(8, 3));
            rendered.painted_area = Some(Rect::new(0, 0, 8, 3));
            let mut panel = ScreenshotPanel {
                visible: true,
                rendered: Some(rendered),
                pixel_screen_size: Some(ratatui::layout::Size::new(12, 6)),
                ..Default::default()
            };
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(12, 6)).unwrap();
            terminal
                .draw(|frame| {
                    frame.render_widget(ratatui::widgets::Paragraph::new("old"), frame.area())
                })
                .unwrap();
            match action {
                "close" => panel.visible = false,
                "replace" => panel.rendered.as_mut().unwrap().painted_area = None,
                "resize" => terminal.backend_mut().resize(10, 5),
                _ => {}
            }
            panel.prepare_frame(&mut terminal).unwrap();
            if action == "stable" {
                assert!(panel.pixel_screen_size.is_some());
                assert_eq!(terminal.backend().buffer()[(0, 0)].symbol(), "o");
            } else {
                assert!(panel.pixel_screen_size.is_none(), "{action}");
                assert!(
                    panel.rendered.as_ref().unwrap().painted_area.is_none(),
                    "{action}"
                );
                assert_eq!(
                    terminal.backend().buffer()[(0, 0)].symbol(),
                    " ",
                    "{action}"
                );
            }
        }
    }

    #[test]
    fn pixel_output_yields_between_bounded_chunks_and_resumes_without_repeating_tiles() {
        let mut picker = Picker::from_fontsize((10, 20));
        picker.set_protocol_type(ProtocolType::Sixel);
        let mut rendered = fixture_rendered(
            &picker,
            image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 0, 0, 255])),
            Size::new(8, 3),
        );
        rendered.prepared.encoded = std::sync::Arc::new(Encoded::Pixels(
            (0..3)
                .map(|y| pipeline::Tile {
                    x: 0,
                    y,
                    data: "x".repeat(32 * 1024),
                })
                .collect(),
        ));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(12, 6)).unwrap();
        let mut total = 0;
        for expected in [1, 2, 3, 3] {
            terminal
                .draw(|frame| {
                    super::render(frame, Rect::new(0, 0, 8, 3), &mut rendered);
                })
                .unwrap();
            let mut output = Vec::new();
            let written = rendered.write_pixels(&mut output).unwrap();
            assert_eq!(written, output.len());
            assert!(written <= pipeline::OUTPUT_BUDGET);
            assert_eq!(rendered.next_tile, expected);
            total += output.iter().filter(|byte| **byte == b'x').count();
        }
        assert_eq!(total, 3 * 32 * 1024);
    }

    #[test]
    fn render_paints_the_capture_into_the_area() {
        let image = image::RgbaImage::from_pixel(400, 400, image::Rgba([200, 40, 40, 255]));
        let mut picker = Picker::from_fontsize((10, 20));
        picker.set_protocol_type(ProtocolType::Halfblocks);
        let mut rendered = fixture_rendered(&picker, image, Size::new(20, 10));

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(20, 10)).unwrap();
        // The prepared protocol only paints cells during frame rendering.
        for _ in 0..3 {
            terminal
                .draw(|frame| {
                    let area = frame.area();
                    super::render(frame, area, &mut rendered);
                })
                .unwrap();
        }

        // Half-blocks paint colored cells, not necessarily block glyphs: a
        // uniform area becomes spaces with a background color.
        let buffer = terminal.backend().buffer();
        let painted = buffer
            .content()
            .iter()
            .filter(|cell| {
                cell.bg != ratatui::style::Color::Reset || cell.fg != ratatui::style::Color::Reset
            })
            .count();
        assert!(painted > 0, "the capture must cover cells");
    }

    #[test]
    fn test_neighbors_wrap_and_skip_duplicates() {
        let shot = |file: &str| ScreenshotRef {
            run_id: "run".into(),
            file: file.into(),
            scenario: String::new(),
            step_text: String::new(),
            step_line: None,
            captured_at: String::new(),
            status: "passed".into(),
            image_path: None,
        };
        let files = |panel: &ScreenshotPanel| {
            panel
                .neighbors()
                .into_iter()
                .map(|shot| shot.file)
                .collect::<Vec<_>>()
        };
        let mut panel = ScreenshotPanel {
            refs: vec![shot("a.png")],
            ..Default::default()
        };
        assert!(files(&panel).is_empty(), "a single capture has no neighbor");
        panel.refs.push(shot("b.png"));
        assert_eq!(files(&panel), ["b.png"]);
        panel.refs.push(shot("c.png"));
        assert_eq!(files(&panel), ["b.png", "c.png"]);
        panel.index = 2;
        assert_eq!(files(&panel), ["a.png", "b.png"]);
    }

    #[test]
    fn relative_feature_path_normalizes_separators() {
        let root = Path::new("proj");
        assert_eq!(
            relative_feature_path(root, Path::new("proj/features/demo.feature")),
            "features/demo.feature"
        );
        assert_eq!(
            relative_feature_path(root, Path::new("proj/features\\demo.feature")),
            "features/demo.feature"
        );
        // A drive root is only a prefix once the platform treats `\` as a
        // separator, so the recorded Windows path can only be stripped there.
        #[cfg(windows)]
        assert_eq!(
            relative_feature_path(
                Path::new("C:/proj"),
                Path::new("C:/proj\\features\\demo.feature")
            ),
            "features/demo.feature"
        );
    }

    #[test]
    fn absolute_recorded_feature_paths_become_project_relative() {
        let root = Path::new("D:/Dev/teshi/fixture");
        assert_eq!(
            normalize_feature(root, "D:\\Dev\\teshi\\fixture\\demo.feature"),
            "demo.feature"
        );
        assert_eq!(
            normalize_feature(root, "\\\\?\\D:\\Dev\\teshi\\fixture\\demo.feature"),
            "demo.feature"
        );
        assert_eq!(
            normalize_feature(root, "D:/Dev/teshi/fixture\\demo.feature"),
            "demo.feature"
        );
        assert_eq!(
            normalize_feature(root, "//?/D:/Dev/teshi/fixture/demo.feature"),
            "demo.feature"
        );
        // A path outside the project keeps its own identity.
        assert_eq!(
            normalize_feature(root, "D:\\Dev\\other\\demo.feature"),
            "D:/Dev/other/demo.feature"
        );
    }

    #[test]
    fn capture_index_keeps_the_newest_run_per_scenario() {
        let dir = tempfile::tempdir().expect("temp project");
        std::fs::create_dir_all(dir.path().join(".teshi/logs/replay-screenshots")).unwrap();
        let feature_path = dir.path().join("demo.feature");
        std::fs::write(
            &feature_path,
            "Feature: Demo\n  Scenario: First\n    Given a\n",
        )
        .unwrap();
        let project = teshi_core::gherkin::parse_project(dir.path());
        let png = {
            let image = image::RgbaImage::from_pixel(4, 2, image::Rgba([1, 2, 3, 255]));
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .expect("encode png");
            bytes.into_inner()
        };

        for _ in 0..2 {
            let mut run =
                teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
            run.screenshot(
                &png,
                serde_json::json!({
                    "case_id":"case","step_id":"L3","feature":"demo.feature",
                    "step_text":"Given a","step_line":3,"status":"passed"
                }),
            )
            .expect("record capture");
        }

        let index = CaptureIndex::scan(&project);

        assert_eq!(index.entries.len(), 1);
        let entry = &index.entries[0];
        assert_eq!(entry.feature, "demo.feature");
        // The recording carried no scenario name, so it is resolved from the
        // step line instead.
        assert_eq!(entry.scenario, "First");
        assert_eq!(entry.count, 1);
    }

    #[test]
    fn capture_index_clears_a_scenario_when_its_newest_run_captured_nothing() {
        let dir = tempfile::tempdir().expect("temp project");
        std::fs::create_dir_all(dir.path().join(".teshi/logs/replay-screenshots")).unwrap();
        std::fs::write(
            dir.path().join("demo.feature"),
            "Feature: Demo\n  Scenario: First\n    Given a\n",
        )
        .unwrap();
        let project = teshi_core::gherkin::parse_project(dir.path());
        let png = {
            let image = image::RgbaImage::from_pixel(4, 2, image::Rgba([1, 2, 3, 255]));
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .expect("encode png");
            bytes.into_inner()
        };
        let mut captured =
            teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
        captured
            .screenshot(
                &png,
                serde_json::json!({
                    "case_id":"case","step_id":"L3","feature":"demo.feature",
                    "step_text":"Given a","step_line":3,"status":"passed"
                }),
            )
            .expect("record capture");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut newer =
            teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
        newer
            .record(serde_json::json!({
                "type":"start_case","case_id":"case","feature":"demo.feature","name":"First"
            }))
            .unwrap();
        newer
            .record(serde_json::json!({"type":"end_run","passed":1,"failed":0}))
            .unwrap();

        let index = CaptureIndex::scan(&project);

        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].scenario, "First");
        assert_eq!(index.entries[0].count, 0);
    }

    #[test]
    fn capture_index_clears_a_scenario_when_a_featureless_newest_run_captured_nothing() {
        let dir = tempfile::tempdir().expect("temp project");
        std::fs::create_dir_all(dir.path().join(".teshi/logs/replay-screenshots")).unwrap();
        std::fs::write(
            dir.path().join("demo.feature"),
            "Feature: Demo\n  Scenario: First\n    Given a\n",
        )
        .unwrap();
        let project = teshi_core::gherkin::parse_project(dir.path());
        let png = {
            let image = image::RgbaImage::from_pixel(4, 2, image::Rgba([1, 2, 3, 255]));
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .expect("encode png");
            bytes.into_inner()
        };
        let mut captured =
            teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
        captured
            .screenshot(
                &png,
                serde_json::json!({
                    "case_id":"f0:s0","step_id":"L3","feature":"demo.feature",
                    "step_text":"Given a","step_line":3,"status":"passed"
                }),
            )
            .expect("record capture");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut newer =
            teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
        // Real dispatch runs record the Feature on planned steps, not start_case.
        newer
            .record(serde_json::json!({
                "type":"start_case","case_id":"f0:s0","name":"First"
            }))
            .unwrap();
        newer
            .record(serde_json::json!({
                "type":"planned_step","case_id":"f0:s0","feature":"demo.feature",
                "step_line":3,"screenshot_required":false
            }))
            .unwrap();
        newer
            .record(serde_json::json!({"type":"end_run","passed":1,"failed":0}))
            .unwrap();

        let index = CaptureIndex::scan(&project);

        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].scenario, "First");
        assert_eq!(index.entries[0].count, 0);
    }

    #[test]
    fn history_index_cache_uses_summary_and_builds_inverted_index() {
        let dir = tempfile::tempdir().expect("temp project");
        let feature_path = dir.path().join("demo.feature");
        std::fs::write(
            &feature_path,
            "Feature: Demo\n  Scenario: Alpha\n    Given a\n",
        )
        .unwrap();
        let project = teshi_core::gherkin::parse_project(dir.path());
        let line_map = build_feature_line_map(&project);

        let mut run = teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
        let id = run.id().to_string();
        run.record(serde_json::json!({
            "type": "start_case",
            "case_id": "c1",
            "feature": "demo.feature",
            "name": "Alpha"
        }))
        .unwrap();
        run.record(serde_json::json!({"type": "end_run", "passed": 1, "failed": 0}))
            .unwrap();
        let run_dir = run.directory().to_path_buf();
        drop(run);

        let summary_path = run_dir.join("summary.json");
        assert!(summary_path.is_file(), "summary.json must be persisted");

        let mut cache = HistoryIndexCache::default();
        let snap = cache.refresh(dir.path(), &line_map);
        assert_eq!(
            snap.scenario_runs.candidates_for("demo.feature", "Alpha"),
            vec![id.clone()]
        );

        // A fresh summary.json is authoritative even when run.json is unreadable.
        let saved_summary = std::fs::read(&summary_path).unwrap();
        let saved_run = std::fs::read(run_dir.join("run.json")).unwrap();
        std::fs::write(run_dir.join("run.json"), b"not json").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(15));
        std::fs::write(&summary_path, saved_summary).unwrap();
        let from_summary = cache.refresh(dir.path(), &line_map);
        assert_eq!(from_summary.recent_runs, vec![id.clone()]);

        // When run.json becomes newer than summary.json, the cache invalidates
        // and falls back to the typed manifest parser.
        std::thread::sleep(std::time::Duration::from_millis(15));
        std::fs::write(run_dir.join("run.json"), saved_run).unwrap();
        let from_manifest = cache.refresh(dir.path(), &line_map);
        assert_eq!(from_manifest.recent_runs, vec![id]);
    }

    #[test]
    fn history_index_preserves_featureless_suffix_and_overflow_runs() {
        let dir = tempfile::tempdir().expect("temp project");
        let nested = dir.path().join("features");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(
            nested.join("demo.feature"),
            "Feature: Demo\n  Scenario: Alpha\n    Given a\n",
        )
        .unwrap();
        let project = teshi_core::gherkin::parse_project(dir.path());
        let line_map = build_feature_line_map(&project);

        // Run 1: featureless start_case (only scenario name recorded).
        let mut run1 =
            teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
        let id1 = run1.id().to_string();
        run1.record(serde_json::json!({
            "type": "start_case",
            "case_id": "c1",
            "name": "Alpha"
        }))
        .unwrap();
        run1.record(serde_json::json!({"type": "end_run", "passed": 1, "failed": 0}))
            .unwrap();
        drop(run1);

        // Run 2: recorded with a prefixed path whose suffix matches `features/demo.feature`.
        std::thread::sleep(std::time::Duration::from_millis(15));
        let mut run2 =
            teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
        let id2 = run2.id().to_string();
        run2.record(serde_json::json!({
            "type": "start_case",
            "case_id": "c2",
            "feature": "repo/features/demo.feature",
            "name": "Alpha"
        }))
        .unwrap();
        run2.record(serde_json::json!({"type": "end_run", "passed": 1, "failed": 0}))
            .unwrap();
        drop(run2);

        let mut cache = HistoryIndexCache::default();
        let mut snap = cache.refresh(dir.path(), &line_map);
        // Featureless runs do not pollute CaptureIndex, but remain discoverable
        // in ScenarioRunIndex alongside suffix-matched runs.
        assert!(
            snap.capture_index
                .entries
                .iter()
                .all(|entry| !entry.feature.is_empty())
        );
        assert_eq!(
            snap.scenario_runs
                .candidates_for("features/demo.feature", "Alpha"),
            vec![id2.clone(), id1.clone()]
        );

        // Overflow runs beyond the eager indexing cap are appended at the tail.
        snap.scenario_runs
            .overflow_runs
            .push("older-overflow-run".to_string());
        assert_eq!(
            snap.scenario_runs
                .candidates_for("features/demo.feature", "Alpha"),
            vec![id2, id1, "older-overflow-run".to_string()]
        );
    }

    #[test]
    fn run_screenshots_keeps_available_captures_of_the_selected_scenario() {
        let events: Vec<Value> = serde_json::json!([
            {"type":"step_screenshot","capture_status":"available","screenshot_file":"a.png",
             "feature":"features/demo.feature","scenario":"First","step_text":"Given a",
             "step_line":4,"status":"passed","captured_at":"2026-01-01T00:00:00Z"},
            {"type":"step_screenshot","capture_status":"failed","screenshot_file":"b.png",
             "feature":"features/demo.feature","scenario":"First"},
            {"type":"step_screenshot","capture_status":"available","screenshot_file":"c.png",
             "feature":"features/demo.feature","scenario":"Second"},
            {"type":"step_screenshot","capture_status":"available","screenshot_file":"d.png",
             "feature":"features/other.feature","scenario":"First"}
        ])
        .as_array()
        .cloned()
        .expect("fixture is an array");

        let shots = run_screenshots(
            Path::new("proj"),
            "run-1",
            &events,
            "features/demo.feature",
            Some("First"),
        );

        assert_eq!(shots.len(), 1);
        assert_eq!(shots[0].file, "a.png");
        assert_eq!(shots[0].run_id, "run-1");
        assert_eq!(shots[0].step_line, Some(4));
        assert_eq!(shots[0].status, "passed");
    }

    #[test]
    fn evidence_round_trip_resolves_the_capture_for_a_feature() {
        let dir = tempfile::tempdir().expect("temp project");
        std::fs::create_dir_all(dir.path().join(".teshi/logs/replay-screenshots")).unwrap();
        let png = {
            let image = image::RgbaImage::from_pixel(4, 2, image::Rgba([10, 20, 30, 255]));
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .expect("encode png");
            bytes.into_inner()
        };
        let file = {
            let mut run =
                teshi_engine::replay_evidence::ReplayEvidenceRun::create(dir.path()).unwrap();
            let event = run
                .screenshot(
                    &png,
                    serde_json::json!({
                        "case_id":"case","step_id":"L4","feature":"features/demo.feature",
                        "step_text":"Given a","step_line":4,"status":"passed","scenario":"First"
                    }),
                )
                .expect("record capture");
            event["screenshot_file"].as_str().unwrap().to_string()
        };

        let shots = screenshots_for(dir.path(), "features/demo.feature", Some("First"));

        assert_eq!(shots.len(), 1);
        let shot = &shots[0];
        assert_eq!(shot.file, file);
        assert_eq!(
            capture_bytes(dir.path(), shot).expect("the capture is readable"),
            png
        );
    }

    #[test]
    fn capture_bytes_rejects_paths_outside_the_run() {
        let dir = tempfile::tempdir().expect("temp project");
        std::fs::create_dir_all(dir.path().join(".teshi/logs/replay-screenshots")).unwrap();
        let shot = ScreenshotRef {
            run_id: "6f0f5f38-0f2e-4b8f-9a3e-9f0f5f380f2e".into(),
            file: "../escape.png".into(),
            scenario: String::new(),
            step_text: String::new(),
            step_line: None,
            captured_at: String::new(),
            status: "passed".into(),
            image_path: None,
        };

        assert!(capture_bytes(dir.path(), &shot).is_err());
    }

    #[test]
    fn capture_path_stays_inside_its_run() {
        let shot = ScreenshotRef {
            run_id: "6f0f5f38-0f2e-4b8f-9a3e-9f0f5f380f2e".into(),
            file: "frame.png".into(),
            scenario: String::new(),
            step_text: String::new(),
            step_line: None,
            captured_at: String::new(),
            status: "passed".into(),
            image_path: None,
        };
        let path = capture_path(Path::new("proj"), &shot);
        assert_eq!(
            path,
            Path::new("proj/.teshi/logs/replay-screenshots")
                .join(&shot.run_id)
                .join("frame.png")
        );
    }
}
