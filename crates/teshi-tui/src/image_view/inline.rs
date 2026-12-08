//! Images drawn inside scrolling panels: the chat transcript and requirement
//! documents.
//!
//! Panels reserve a fixed box of cells for each image, so layout never depends
//! on whether or when the pixels arrive. Decoding and protocol encoding run on
//! a background thread; the UI thread only places finished images.
//!
//! Sixel and iTerm2 pixels live outside Ratatui's buffer, over cells that keep
//! the panel's own content. Text printed into one of those cells replaces its
//! pixels, so each placement records the cells it was drawn over, and a
//! placement whose cells changed is drawn again from its first row.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

use ratatui::Frame;
use ratatui::backend::Backend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Rect, Size};
use ratatui_image::picker::Picker;
use unicode_width::UnicodeWidthStr;

use super::pipeline::{self, Encoded, Prepared};
use super::viewport::{ViewState, Viewport};

/// Decoded images kept ready for placement.
const MAX_ENTRIES: usize = 48;
/// Largest source file decoded for an inline preview.
const MAX_SOURCE_BYTES: u64 = 50 * 1024 * 1024;
/// How long file metadata is reused before re-statting on the UI thread.
const META_CACHE_TTL: Duration = Duration::from_millis(500);

/// What a panel should show in a reserved image box this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineState {
    /// Pixels are placed (or will be once the visible rows are written).
    Shown,
    /// Still decoding in the background.
    Loading,
    /// The image cannot be shown; the reason is user-facing.
    Failed(String),
    /// The terminal has no pixel protocol, or only part of a Kitty image is visible.
    Placeholder,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    length: u64,
    modified: Option<SystemTime>,
    cols: u16,
    rows: u16,
}

enum Entry {
    Loading,
    Ready(Arc<Prepared>),
    Failed(String),
}

/// One visible part of a placed image.
#[derive(Clone)]
struct Slot {
    key: Key,
    prepared: Arc<Prepared>,
    /// Screen cells showing image rows `skip..skip + area.height`.
    area: Rect,
    skip: u16,
    /// The panel's cells in `area` when the pixels were drawn: while the frame
    /// still holds them, nothing has been printed over the image.
    cells: Vec<Cell>,
}

impl Slot {
    fn same_place(&self, other: &Slot) -> bool {
        self.key == other.key && self.area == other.area && self.skip == other.skip
    }

    /// Whether the frame still holds the cells the pixels were drawn over.
    fn still_placed(&self, buffer: &Buffer) -> bool {
        self.cells.len() == self.area.area() as usize
            && self
                .area
                .positions()
                .zip(&self.cells)
                .all(|(position, cell)| buffer.cell(position).is_some_and(|now| now == cell))
    }
}

struct Painted {
    slot: Slot,
    next_tile: usize,
}

struct Job {
    key: Key,
    picker: Picker,
}

enum JobOutcome {
    Ready(Prepared),
    Failed(String),
    Cancelled,
}

/// Prepared pixel work extracted from the finished frame buffer so the caller
/// can drop its borrow on `Terminal` before writing to the backend.
pub struct InlineFramePlan {
    repair_cells: Vec<(u16, u16, Cell)>,
    screen_height: u16,
    has_work: bool,
}

impl InlineFramePlan {
    /// Whether [`InlineImages::flush_frame`] has anything to write.
    pub fn has_work(&self) -> bool {
        self.has_work
    }
}

type CachedFileMeta = (Instant, Result<(u64, Option<SystemTime>), String>);

/// Inline image placement and pixel output owned by the app.
#[derive(Default)]
pub struct InlineImages {
    picker: Option<Picker>,
    entries: HashMap<Key, (Entry, u64)>,
    meta_cache: HashMap<PathBuf, CachedFileMeta>,
    frame: Vec<Slot>,
    frame_requested_keys: HashSet<Key>,
    wanted_keys: Arc<Mutex<HashSet<Key>>>,
    painted: Vec<Painted>,
    frame_number: u64,
    screen: Option<Size>,
    jobs: Option<mpsc::Sender<Job>>,
    results: Option<mpsc::Receiver<(Key, JobOutcome)>>,
    pending: usize,
}

impl InlineImages {
    /// Use `picker` for pixel output; `None` keeps every image a placeholder.
    pub fn set_picker(&mut self, picker: Option<Picker>) {
        self.picker = picker;
        self.entries.clear();
    }

    /// Whether images draw as pixels rather than placeholders.
    pub fn has_pixels(&self) -> bool {
        self.picker.is_some()
    }

    /// Pixel size of one terminal cell, when images draw as pixels.
    pub fn font_size(&self) -> Option<(u16, u16)> {
        self.picker.as_ref().map(Picker::font_size)
    }

    /// Starts a frame; placements from the previous frame are forgotten.
    pub fn begin_frame(&mut self) {
        self.frame.clear();
        self.frame_requested_keys.clear();
        self.frame_number += 1;
    }

    fn cached_metadata(&mut self, path: &Path) -> Result<(u64, Option<SystemTime>), String> {
        let now = Instant::now();
        if let Some((checked_at, cached)) = self.meta_cache.get(path)
            && now.duration_since(*checked_at) < META_CACHE_TTL
        {
            return cached.clone();
        }
        let result = match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => Ok((metadata.len(), metadata.modified().ok())),
            Ok(_) => Err("not a file".into()),
            Err(_) => Err("file not found".into()),
        };
        if self.meta_cache.len() >= MAX_ENTRIES * 2 {
            self.meta_cache
                .retain(|_, (checked_at, _)| now.duration_since(*checked_at) < META_CACHE_TTL);
        }
        self.meta_cache
            .insert(path.to_path_buf(), (now, result.clone()));
        result
    }

    /// Place the image at `path`, fitted to a `cols` x `rows` box whose rows
    /// `skip..` are visible at `area`.
    ///
    /// Call after the panel has drawn its text: the box cells are overwritten.
    /// Returns what the panel should draw over the box when nothing is shown.
    pub fn place(
        &mut self,
        frame: &mut Frame<'_>,
        path: &Path,
        (cols, rows): (u16, u16),
        area: Rect,
        skip: u16,
    ) -> InlineState {
        let Some(picker) = self.picker.clone() else {
            return InlineState::Placeholder;
        };
        let area = area.intersection(frame.area());
        if area.is_empty() || cols == 0 || rows == 0 {
            return InlineState::Placeholder;
        }
        let (length, modified) = match self.cached_metadata(path) {
            Ok(info) => info,
            Err(reason) => return InlineState::Failed(reason),
        };
        let key = Key {
            path: path.to_path_buf(),
            length,
            modified,
            cols,
            rows,
        };
        self.frame_requested_keys.insert(key.clone());
        let prepared = match self.entries.get_mut(&key) {
            Some((entry, used)) => {
                *used = self.frame_number;
                match entry {
                    Entry::Ready(prepared) => prepared.clone(),
                    Entry::Loading => return InlineState::Loading,
                    Entry::Failed(reason) => return InlineState::Failed(reason.clone()),
                }
            }
            None => {
                self.submit(key, picker);
                return InlineState::Loading;
            }
        };
        let cells = prepared.cells;
        // Fit never upscales past 100%; when the image is smaller than `area`,
        // keep native size and center it instead of pinning to the top-left.
        let draw_w = area.width.min(cells.width);
        let draw_h = area.height.min(cells.height.saturating_sub(skip));
        let visible = Rect::new(
            area.x + area.width.saturating_sub(draw_w) / 2,
            area.y + area.height.saturating_sub(draw_h) / 2,
            draw_w,
            draw_h,
        );
        if visible.is_empty() {
            return InlineState::Shown;
        }
        match prepared.encoded.as_ref() {
            Encoded::Cells(protocol) => {
                // Kitty placements cannot be clipped by rows.
                if skip > 0 || visible.height < cells.height || visible.width < cells.width {
                    return InlineState::Placeholder;
                }
                frame.render_widget(ratatui_image::Image::new(protocol), visible);
            }
            Encoded::Pixels(_) => {
                let cells = snapshot(frame.buffer_mut(), visible);
                self.frame.push(Slot {
                    key,
                    prepared,
                    area: visible,
                    skip,
                    cells,
                });
            }
        }
        InlineState::Shown
    }

    fn submit(&mut self, key: Key, picker: Picker) {
        if let Ok(mut wanted) = self.wanted_keys.lock() {
            wanted.insert(key.clone());
        }
        if self.jobs.is_none() {
            let (jobs, inbox) = mpsc::channel::<Job>();
            let (outbox, results) = mpsc::channel();
            let wanted = Arc::clone(&self.wanted_keys);
            let spawned = std::thread::Builder::new()
                .name("teshi-inline-images".into())
                .spawn(move || {
                    for job in inbox {
                        let still_wanted = wanted
                            .lock()
                            .map(|set| set.contains(&job.key))
                            .unwrap_or(true);
                        let outcome = if still_wanted {
                            match prepare(&job) {
                                Ok(prepared) => JobOutcome::Ready(prepared),
                                Err(error) => JobOutcome::Failed(format!("{error:#}")),
                            }
                        } else {
                            JobOutcome::Cancelled
                        };
                        if outbox.send((job.key, outcome)).is_err() {
                            return;
                        }
                    }
                });
            if let Err(error) = spawned {
                self.entries
                    .insert(key, (Entry::Failed(error.to_string()), self.frame_number));
                return;
            }
            self.jobs = Some(jobs);
            self.results = Some(results);
        }
        let sent = self.jobs.as_ref().is_some_and(|jobs| {
            jobs.send(Job {
                key: key.clone(),
                picker,
            })
            .is_ok()
        });
        let entry = if sent {
            self.pending += 1;
            Entry::Loading
        } else {
            Entry::Failed("image worker stopped".into())
        };
        self.entries.insert(key, (entry, self.frame_number));
    }

    /// Collects finished background work without blocking.
    ///
    /// Returns `true` if any completed result changed image readiness.
    pub fn poll(&mut self) -> bool {
        let Some(results) = &self.results else {
            return false;
        };
        let mut changed = false;
        while let Ok((key, outcome)) = results.try_recv() {
            self.pending = self.pending.saturating_sub(1);
            match outcome {
                JobOutcome::Ready(prepared) => {
                    self.entries
                        .insert(key, (Entry::Ready(Arc::new(prepared)), self.frame_number));
                    changed = true;
                }
                JobOutcome::Failed(reason) => {
                    self.entries
                        .insert(key, (Entry::Failed(reason), self.frame_number));
                    changed = true;
                }
                JobOutcome::Cancelled => {
                    if matches!(self.entries.get(&key), Some((Entry::Loading, _))) {
                        self.entries.remove(&key);
                    }
                }
            }
        }
        if self.entries.len() > MAX_ENTRIES {
            let mut ages: Vec<(u64, Key)> = self
                .entries
                .iter()
                .filter(|(_, (entry, _))| !matches!(entry, Entry::Loading))
                .map(|(key, (_, used))| (*used, key.clone()))
                .collect();
            ages.sort_by_key(|(used, _)| *used);
            let excess = self.entries.len() - MAX_ENTRIES;
            for (_, key) in ages.into_iter().take(excess) {
                self.entries.remove(&key);
            }
        }
        changed
    }

    /// Whether pending pixel tiles still need prompt 4ms loop iterations to finish streaming.
    pub fn has_pending_tiles(&self) -> bool {
        self.painted
            .iter()
            .any(|painted| painted.next_tile < tile_count(&painted.slot))
    }

    /// Whether background image decoding jobs are currently in flight.
    pub fn has_pending_loading(&self) -> bool {
        self.pending > 0
    }

    /// Whether decoding or pixel output still needs prompt loop iterations.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_busy(&self) -> bool {
        self.has_pending_loading() || self.has_pending_tiles()
    }

    /// Whether [`Self::plan_frame`] has anything to reconcile, place, or erase.
    pub fn has_work(&self) -> bool {
        !self.frame.is_empty() || !self.painted.is_empty() || self.pending > 0
    }

    /// Screen cells this frame covers with Sixel or iTerm2 pixels.
    ///
    /// Anything drawn into these cells after [`Self::place`] withholds the
    /// whole placement for the frame, so pointer tints must leave them alone.
    pub fn pixel_areas(&self) -> impl Iterator<Item = Rect> + '_ {
        self.frame.iter().map(|slot| slot.area)
    }

    /// Forget what is on screen after the terminal was cleared.
    pub fn forget_painted(&mut self) {
        self.painted.clear();
    }

    /// Reconciles this frame's placements against `buffer` without cloning the
    /// entire screen buffer, returning the minimal work for [`Self::flush_frame`].
    pub fn plan_frame(&mut self, buffer: &Buffer, suppressed: bool) -> InlineFramePlan {
        if self.pending > 0
            && let Ok(mut wanted) = self.wanted_keys.lock()
        {
            wanted.clear();
            wanted.extend(self.frame_requested_keys.iter().cloned());
        }
        let screen = buffer.area.as_size();
        if self.screen != Some(screen) {
            // Ratatui clears the screen on resize, so nothing old remains.
            self.screen = Some(screen);
            self.painted.clear();
        }
        let current: Vec<Slot> = if suppressed {
            Vec::new()
        } else {
            std::mem::take(&mut self.frame)
                .into_iter()
                .filter(|slot| slot.still_placed(buffer))
                .collect()
        };
        let mut stale = Vec::new();
        let mut kept = Vec::new();
        for painted in std::mem::take(&mut self.painted) {
            match current.iter().find(|slot| slot.same_place(&painted.slot)) {
                Some(_) => kept.push(painted),
                None => stale.push(painted.slot.area),
            }
        }
        for slot in current {
            if !kept.iter().any(|painted| painted.slot.same_place(&slot)) {
                kept.push(Painted { slot, next_tile: 0 });
            }
        }
        let repair = if stale.is_empty() {
            Vec::new()
        } else {
            let cells = repair_cells(buffer, &stale);
            // Placements under any repainted cell must be drawn again. A wide
            // glyph at a repair's edge reaches one column past the stale area.
            for painted in &mut kept {
                let area = painted.slot.area;
                if cells.iter().any(|(x, y, cell)| {
                    let width = cell.symbol().width().max(1) as u16;
                    area.intersects(Rect::new(*x, *y, width, 1))
                }) {
                    painted.next_tile = 0;
                }
            }
            cells
        };
        let has_tiles = kept
            .iter()
            .any(|painted| painted.next_tile < tile_count(&painted.slot));
        let has_work = !repair.is_empty() || has_tiles;
        self.painted = kept;
        InlineFramePlan {
            repair_cells: repair,
            screen_height: screen.height,
            has_work,
        }
    }

    /// Writes stale-cell repairs and a bounded amount of new pixel output for a
    /// plan created by [`Self::plan_frame`].
    ///
    /// # Errors
    /// Returns terminal write errors.
    pub fn flush_frame<B: Backend + Write>(
        &mut self,
        backend: &mut B,
        plan: InlineFramePlan,
    ) -> io::Result<()> {
        if !plan.has_work {
            return Ok(());
        }
        let repaired = !plan.repair_cells.is_empty();
        if repaired {
            backend.write_all(b"\x1b7")?;
            backend.draw(plan.repair_cells.iter().map(|(x, y, cell)| (*x, *y, cell)))?;
            backend.write_all(b"\x1b8")?;
        }
        let mut written = 0;
        for painted in &mut self.painted {
            written += write_tiles(
                backend,
                painted,
                pipeline::OUTPUT_BUDGET - written,
                plan.screen_height,
            )?;
            if written >= pipeline::OUTPUT_BUDGET {
                break;
            }
        }
        if written > 0 || repaired {
            Write::flush(backend)?;
        }
        Ok(())
    }

    /// Reconciles this frame's placements with what is on screen, then writes
    /// stale-cell repairs and a bounded amount of new pixel output.
    ///
    /// `buffer` is the frame just flushed. `suppressed` hides every image, for
    /// overlays that own the pixel layer.
    ///
    /// # Errors
    /// Returns terminal write errors.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn finish_frame<B: Backend + Write>(
        &mut self,
        backend: &mut B,
        buffer: &Buffer,
        suppressed: bool,
    ) -> io::Result<()> {
        let plan = self.plan_frame(buffer, suppressed);
        self.flush_frame(backend, plan)
    }
}

/// Copies the frame's cells in `area`, so a later frame can tell whether the
/// panel still shows them.
fn snapshot(buffer: &Buffer, area: Rect) -> Vec<Cell> {
    area.positions()
        .filter_map(|position| buffer.cell(position).cloned())
        .collect()
}

/// The cells that repaint `areas` from `buffer`, in the order a backend draws.
///
/// The backend prints consecutive cells without moving the cursor, and a
/// wide glyph already advances it by its full width. Its trailing cells are
/// therefore left out, as Ratatui's own diff does: printing them as well
/// shifts the rest of the row right, onto cells the next diff believes blank.
/// A row that starts inside a wide glyph is widened to repaint that glyph.
fn repair_cells(buffer: &Buffer, areas: &[Rect]) -> Vec<(u16, u16, Cell)> {
    let mut cells = Vec::new();
    for area in areas {
        for y in area.top()..area.bottom() {
            let mut x = area.left();
            if let Some(lead) = x.checked_sub(1)
                && buffer
                    .cell((lead, y))
                    .is_some_and(|cell| !cell.skip && cell.symbol().width() > 1)
            {
                x = lead;
            }
            let mut covered = 0;
            while x < area.right() {
                let Some(cell) = buffer.cell((x, y)) else {
                    break;
                };
                if covered > 0 {
                    covered -= 1;
                } else if !cell.skip {
                    cells.push((x, y, cell.clone()));
                    covered = cell.symbol().width().saturating_sub(1);
                }
                x += 1;
            }
        }
    }
    cells
}

fn tile_count(slot: &Slot) -> usize {
    match slot.prepared.encoded.as_ref() {
        Encoded::Pixels(tiles) => tiles.len(),
        Encoded::Cells(_) => 0,
    }
}

/// Writes the visible rows of one placement, resuming at `next_tile`, within `budget` bytes.
fn write_tiles(
    writer: &mut impl Write,
    painted: &mut Painted,
    budget: usize,
    screen_height: u16,
) -> io::Result<usize> {
    let slot = &painted.slot;
    let Encoded::Pixels(tiles) = slot.prepared.encoded.as_ref() else {
        return Ok(0);
    };
    let mut bytes = 0;
    while let Some(tile) = tiles.get(painted.next_tile) {
        let Some(row) = placement_row(slot, tile, screen_height) else {
            painted.next_tile += 1;
            continue;
        };
        // Positioned absolutely, with no cursor save and restore: a payload
        // leaves the cursor wherever the terminal puts it, and a restore that
        // disagrees prints the rest of the frame a row or a column off.
        let prefix = format!("\x1b[{};{}H", row + 1, slot.area.x + tile.x + 1);
        let wire_bytes = prefix.len() + tile.data.len();
        // Always make progress, even when one tile exceeds what is left.
        if bytes > 0 && bytes + wire_bytes > budget {
            break;
        }
        writer.write_all(prefix.as_bytes())?;
        writer.write_all(tile.data.as_bytes())?;
        bytes += wire_bytes;
        painted.next_tile += 1;
    }
    Ok(bytes)
}

/// The screen row `tile` draws, or None where drawing it would be unsafe.
///
/// A Sixel row's last band reaches into the row below it, and a terminal that
/// moves below a payload scrolls for it: the bottom row keeps its text.
fn placement_row(slot: &Slot, tile: &pipeline::Tile, screen_height: u16) -> Option<u16> {
    let offset = tile.y.checked_sub(slot.skip)?;
    if offset >= slot.area.height || tile.x >= slot.area.width {
        return None;
    }
    let row = slot.area.y + offset;
    (row + 1 < screen_height).then_some(row)
}

fn prepare(job: &Job) -> anyhow::Result<Prepared> {
    anyhow::ensure!(
        job.key.length <= MAX_SOURCE_BYTES,
        "image is larger than {} MB",
        MAX_SOURCE_BYTES / (1024 * 1024)
    );
    let bytes = std::fs::read(&job.key.path)?;
    let image = crate::chat_images::decode(&bytes)?;
    pipeline::prepare_image(
        &image,
        &job.picker,
        ViewState::default(),
        Viewport::new(
            Size::new(job.key.cols, job.key.rows),
            job.picker.font_size(),
        ),
        &|| false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui_image::picker::ProtocolType;

    fn sixel_images(dir: &Path) -> (InlineImages, PathBuf) {
        let path = dir.join("shot.png");
        image::RgbaImage::from_pixel(80, 40, image::Rgba([200, 40, 40, 255]))
            .save(&path)
            .unwrap();
        let mut picker = Picker::from_fontsize((10, 20));
        picker.set_protocol_type(ProtocolType::Sixel);
        let mut images = InlineImages::default();
        images.set_picker(Some(picker));
        (images, path)
    }

    /// Draws one frame placing `path` at `area`, and returns the reported state
    /// with everything written to the terminal after the frame. `overdraw`
    /// prints a panel over the whole frame, as a popup does.
    fn frame(
        images: &mut InlineImages,
        terminal: &mut ratatui::Terminal<TestBackend>,
        path: &Path,
        area: Option<Rect>,
        overdraw: bool,
    ) -> (InlineState, Vec<u8>) {
        images.begin_frame();
        let mut state = InlineState::Placeholder;
        let completed = terminal
            .draw(|frame| {
                if let Some(area) = area {
                    state = images.place(frame, path, (8, 2), area, 0);
                }
                if overdraw {
                    // A popup over the image box: its border cells replace the
                    // pixels, so the placement must be drawn again afterwards.
                    frame.render_widget(ratatui::widgets::Block::bordered(), Rect::new(1, 1, 8, 2));
                }
            })
            .unwrap();
        let buffer = completed.buffer.clone();
        let mut output = Vec::new();
        let mut sink = Sink {
            inner: TestBackend::new(buffer.area.width, buffer.area.height),
            output: &mut output,
        };
        images.finish_frame(&mut sink, &buffer, false).unwrap();
        (state, output)
    }

    fn wait_ready(images: &mut InlineImages) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while images.pending > 0 {
            assert!(std::time::Instant::now() < deadline, "decode timed out");
            std::thread::sleep(std::time::Duration::from_millis(5));
            images.poll();
        }
    }

    /// A backend that records raw writes, so tests can inspect pixel output.
    struct Sink<'a> {
        inner: TestBackend,
        output: &'a mut Vec<u8>,
    }

    impl Write for Sink<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.output.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Backend for Sink<'_> {
        fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
        where
            I: Iterator<Item = (u16, u16, &'a Cell)>,
        {
            for (x, y, cell) in content {
                self.output
                    .extend_from_slice(format!("[{x},{y}]{}", cell.symbol()).as_bytes());
            }
            Ok(())
        }
        fn hide_cursor(&mut self) -> io::Result<()> {
            self.inner.hide_cursor()
        }
        fn show_cursor(&mut self) -> io::Result<()> {
            self.inner.show_cursor()
        }
        fn get_cursor_position(&mut self) -> io::Result<ratatui::layout::Position> {
            self.inner.get_cursor_position()
        }
        fn set_cursor_position<P: Into<ratatui::layout::Position>>(
            &mut self,
            position: P,
        ) -> io::Result<()> {
            self.inner.set_cursor_position(position)
        }
        fn clear(&mut self) -> io::Result<()> {
            self.inner.clear()
        }
        fn size(&self) -> io::Result<Size> {
            self.inner.size()
        }
        fn window_size(&mut self) -> io::Result<ratatui::backend::WindowSize> {
            self.inner.window_size()
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn test_placeholder_without_a_pixel_protocol() {
        let mut images = InlineImages::default();
        let mut terminal = ratatui::Terminal::new(TestBackend::new(20, 6)).unwrap();
        let (state, output) = frame(
            &mut images,
            &mut terminal,
            Path::new("any.png"),
            Some(Rect::new(0, 0, 8, 2)),
            false,
        );
        assert_eq!(state, InlineState::Placeholder);
        assert!(output.is_empty());
    }

    #[test]
    fn test_missing_file_reports_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let (mut images, _) = sixel_images(dir.path());
        let mut terminal = ratatui::Terminal::new(TestBackend::new(20, 6)).unwrap();
        let (state, _) = frame(
            &mut images,
            &mut terminal,
            &dir.path().join("gone.png"),
            Some(Rect::new(0, 0, 8, 2)),
            false,
        );
        assert_eq!(state, InlineState::Failed("file not found".into()));
    }

    #[test]
    fn test_pixels_are_written_once_and_erased_when_the_placement_moves() {
        let dir = tempfile::tempdir().unwrap();
        let (mut images, path) = sixel_images(dir.path());
        let mut terminal = ratatui::Terminal::new(TestBackend::new(20, 6)).unwrap();
        let first = Some(Rect::new(1, 1, 8, 2));
        assert_eq!(
            frame(&mut images, &mut terminal, &path, first, false).0,
            InlineState::Loading
        );
        wait_ready(&mut images);
        let (state, output) = frame(&mut images, &mut terminal, &path, first, false);
        assert_eq!(state, InlineState::Shown);
        assert!(output.starts_with(b"\x1b[2;2H\x1bP"), "{output:?}");
        let (_, idle) = frame(&mut images, &mut terminal, &path, first, false);
        assert!(idle.is_empty(), "an unchanged placement is not resent");
        let (_, moved) = frame(
            &mut images,
            &mut terminal,
            &path,
            Some(Rect::new(1, 3, 8, 2)),
            false,
        );
        let moved = String::from_utf8_lossy(&moved);
        assert!(moved.contains("[1,1] "), "old cells are repainted: {moved}");
        assert!(
            moved.contains("\x1b[4;2H"),
            "pixels follow the move: {moved}"
        );
        let (_, gone) = frame(&mut images, &mut terminal, &path, None, false);
        assert!(String::from_utf8_lossy(&gone).contains("[1,3] "));
        assert!(!images.is_busy());
    }

    #[test]
    fn test_an_overdrawn_placement_is_drawn_again_when_the_overdraw_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (mut images, path) = sixel_images(dir.path());
        let mut terminal = ratatui::Terminal::new(TestBackend::new(20, 6)).unwrap();
        let area = Some(Rect::new(1, 1, 8, 2));
        frame(&mut images, &mut terminal, &path, area, false);
        wait_ready(&mut images);
        let (_, shown) = frame(&mut images, &mut terminal, &path, area, false);
        assert!(String::from_utf8_lossy(&shown).contains("\x1bP"));
        let (state, covered) = frame(&mut images, &mut terminal, &path, area, true);
        assert_eq!(state, InlineState::Shown);
        let covered = String::from_utf8_lossy(&covered);
        assert!(
            !covered.contains("\x1bP"),
            "a popup over the image keeps its own cells: {covered:?}"
        );
        let (_, again) = frame(&mut images, &mut terminal, &path, area, false);
        let again = String::from_utf8_lossy(&again);
        assert!(
            again.contains("\x1bP"),
            "the pixels return once the popup is gone: {again:?}"
        );
    }

    #[test]
    fn test_repair_skips_wide_glyph_trailing_cells() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 8, 2));
        buffer.set_string(0, 0, "生成ab", ratatui::style::Style::default());
        buffer.set_string(0, 1, "x生", ratatui::style::Style::default());
        let drawn = |areas: &[Rect]| {
            repair_cells(&buffer, areas)
                .into_iter()
                .map(|(x, y, cell)| (x, y, cell.symbol().to_string()))
                .collect::<Vec<_>>()
        };
        let cell = |x, y, symbol: &str| (x, y, symbol.to_string());

        assert_eq!(
            drawn(&[Rect::new(0, 0, 6, 1)]),
            [
                cell(0, 0, "生"),
                cell(2, 0, "成"),
                cell(4, 0, "a"),
                cell(5, 0, "b")
            ],
            "a trailing cell printed after its glyph shifts the row right"
        );
        assert_eq!(
            drawn(&[Rect::new(1, 0, 2, 1)]),
            [cell(0, 0, "生"), cell(2, 0, "成")],
            "a row starting inside a wide glyph repaints the whole glyph"
        );
        assert_eq!(
            drawn(&[Rect::new(2, 1, 2, 1)]),
            [cell(1, 1, "生"), cell(3, 1, " ")]
        );
    }

    /// Draws `text` and then `places`, and returns what [`InlineImages::finish_frame`]
    /// wrote after the frame.
    fn draw_frame(
        images: &mut InlineImages,
        terminal: &mut ratatui::Terminal<TestBackend>,
        text: &[(u16, u16, &str)],
        places: &[(&Path, (u16, u16), Rect)],
    ) -> String {
        images.begin_frame();
        let completed = terminal
            .draw(|frame| {
                for (x, y, line) in text {
                    frame
                        .buffer_mut()
                        .set_string(*x, *y, *line, ratatui::style::Style::default());
                }
                for (path, size, area) in places {
                    images.place(frame, path, *size, *area, 0);
                }
            })
            .unwrap();
        let buffer = completed.buffer.clone();
        let mut output = Vec::new();
        let mut sink = Sink {
            inner: TestBackend::new(buffer.area.width, buffer.area.height),
            output: &mut output,
        };
        images.finish_frame(&mut sink, &buffer, false).unwrap();
        String::from_utf8_lossy(&output).into_owned()
    }

    #[test]
    fn test_repair_of_a_moved_image_never_prints_wide_glyph_trailing_cells() {
        let dir = tempfile::tempdir().unwrap();
        let (mut images, path) = sixel_images(dir.path());
        let mut terminal = ratatui::Terminal::new(TestBackend::new(20, 6)).unwrap();
        let old = (path.as_path(), (8, 2), Rect::new(1, 1, 8, 2));
        draw_frame(&mut images, &mut terminal, &[], &[old]);
        wait_ready(&mut images);
        draw_frame(&mut images, &mut terminal, &[], &[old]);
        let moved = (path.as_path(), (8, 2), Rect::new(1, 3, 8, 2));
        let repaired = draw_frame(&mut images, &mut terminal, &[(0, 1, "x生成文字")], &[moved]);
        assert!(
            repaired.contains("[1,1]生[3,1]成[5,1]文[7,1]字"),
            "each glyph is repainted at its own column: {repaired:?}"
        );
        for trailing in ["[2,1]", "[4,1]", "[6,1]", "[8,1]"] {
            assert!(
                !repaired.contains(trailing),
                "{trailing} would shift the row right: {repaired:?}"
            );
        }
    }

    #[test]
    fn test_a_repair_widened_into_a_kept_image_redraws_that_image() {
        let dir = tempfile::tempdir().unwrap();
        let (mut images, path) = sixel_images(dir.path());
        let mut terminal = ratatui::Terminal::new(TestBackend::new(20, 6)).unwrap();
        // The glyph at column 1 sits in the kept image and reaches into the
        // stale one, so repairing the stale image repaints column 1 as well.
        let text = [(0, 1, "x生")];
        let kept = (path.as_path(), (2, 1), Rect::new(0, 1, 2, 1));
        let stale = (path.as_path(), (8, 2), Rect::new(2, 1, 8, 2));
        draw_frame(&mut images, &mut terminal, &text, &[kept, stale]);
        wait_ready(&mut images);
        let shown = draw_frame(&mut images, &mut terminal, &text, &[kept, stale]);
        assert!(shown.contains("\x1b[2;1H\x1bP"), "{shown:?}");
        assert!(!images.is_busy());

        let repaired = draw_frame(&mut images, &mut terminal, &text, &[kept]);
        assert!(repaired.contains("[1,1]生"), "{repaired:?}");
        assert!(
            repaired.contains("\x1b[2;1H\x1bP"),
            "the kept image under the repainted glyph is drawn again: {repaired:?}"
        );
    }

    #[test]
    fn test_the_bottom_screen_row_keeps_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let (mut images, path) = sixel_images(dir.path());
        let mut terminal = ratatui::Terminal::new(TestBackend::new(20, 3)).unwrap();
        let area = Some(Rect::new(0, 2, 8, 1));
        frame(&mut images, &mut terminal, &path, area, false);
        wait_ready(&mut images);
        let (state, output) = frame(&mut images, &mut terminal, &path, area, false);
        assert_eq!(state, InlineState::Shown);
        assert!(
            String::from_utf8_lossy(&output).is_empty(),
            "a band that would scroll the screen is not drawn"
        );
    }

    #[test]
    fn test_partially_visible_images_write_only_visible_rows() {
        let dir = tempfile::tempdir().unwrap();
        let (mut images, path) = sixel_images(dir.path());
        let mut terminal = ratatui::Terminal::new(TestBackend::new(20, 6)).unwrap();
        images.begin_frame();
        terminal
            .draw(|frame| {
                images.place(frame, &path, (8, 2), Rect::new(0, 0, 8, 1), 1);
            })
            .unwrap();
        wait_ready(&mut images);
        images.begin_frame();
        let completed = terminal
            .draw(|frame| {
                assert_eq!(
                    images.place(frame, &path, (8, 2), Rect::new(0, 0, 8, 1), 1),
                    InlineState::Shown
                );
            })
            .unwrap();
        let buffer = completed.buffer.clone();
        let mut output = Vec::new();
        let mut sink = Sink {
            inner: TestBackend::new(20, 6),
            output: &mut output,
        };
        images.finish_frame(&mut sink, &buffer, false).unwrap();
        let text = String::from_utf8_lossy(&output);
        assert_eq!(text.matches("\x1b[1;1H").count(), 1, "{text:?}");
        assert!(!text.contains("\x1b[2;1H"), "hidden row 0 is not drawn");
    }
}
