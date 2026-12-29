//! Gherkin tag filtering for the Explore Features pane.
//!
//! Startup scans paths only, so the tag pool is built by a background worker
//! that parses each Feature once and keeps just tag names plus the tags that
//! apply to each scenario. Results arrive one file at a time and are cached by
//! a lightweight file stamp, so editing a file reparses only that file.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Color;
use teshi_core::authoring::TESHI_TP_TAG_PREFIX;
use teshi_core::gherkin::{BddFeature, BddScenario};

use crate::app::{App, ColumnFocus, MainTab};
use crate::theme;

/// Maximum rows the tag strip may occupy inside the Features pane.
pub(crate) const MAX_TAG_ROWS: usize = 2;

/// Metadata-only stamp; a Feature is reparsed only when it changes.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

fn file_stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(Stamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

/// Compact tag projection of one Feature file.
struct FileTagInfo {
    /// Distinct tags appearing anywhere in the file, excluding `@teshi-tp:`.
    pool: Vec<String>,
    /// Effective tags per scenario, in `all_scenarios()` order.
    scenarios: Vec<Vec<String>>,
}

struct TagResult {
    path: PathBuf,
    info: Option<FileTagInfo>,
    stamp: Option<Stamp>,
}

/// Effective tags of one scenario: its own, its Rule's, its Feature's, and its
/// Examples' tags. File-level tags therefore apply to every scenario.
pub(crate) fn effective_scenario_tags(feature: &BddFeature) -> Vec<Vec<String>> {
    let mut tagged: Vec<(usize, Vec<String>)> = Vec::new();
    for rule in &feature.rules {
        for scenario in &rule.scenarios {
            let mut tags = feature.tags.clone();
            tags.extend(rule.tags.iter().cloned());
            tags.extend(scenario.tags.iter().cloned());
            for table in &scenario.examples {
                tags.extend(table.tags.iter().cloned());
            }
            tagged.push((scenario.line_number, tags));
        }
    }
    for scenario in &feature.scenarios {
        let mut tags = feature.tags.clone();
        tags.extend(scenario.tags.iter().cloned());
        for table in &scenario.examples {
            tags.extend(table.tags.iter().cloned());
        }
        tagged.push((scenario.line_number, tags));
    }
    tagged.sort_by_key(|(line, _)| *line);
    tagged.into_iter().map(|(_, tags)| tags).collect()
}

fn is_indexable_tag(tag: &str) -> bool {
    !tag.starts_with(TESHI_TP_TAG_PREFIX)
}

fn collect_pool(into: &mut BTreeSet<String>, tags: &[String]) {
    for tag in tags.iter().filter(|tag| is_indexable_tag(tag)) {
        into.insert(tag.clone());
    }
}

fn pool_tags(feature: &BddFeature) -> Vec<String> {
    let mut pool = BTreeSet::new();
    collect_pool(&mut pool, &feature.tags);
    for rule in &feature.rules {
        collect_pool(&mut pool, &rule.tags);
        for scenario in &rule.scenarios {
            collect_pool(&mut pool, &scenario.tags);
            for table in &scenario.examples {
                collect_pool(&mut pool, &table.tags);
            }
        }
    }
    for scenario in &feature.scenarios {
        collect_pool(&mut pool, &scenario.tags);
        for table in &scenario.examples {
            collect_pool(&mut pool, &table.tags);
        }
    }
    pool.into_iter().collect()
}

fn tags_have_all(tags: &[String], selected: &BTreeSet<String>) -> bool {
    selected
        .iter()
        .all(|wanted| tags.iter().any(|tag| tag == wanted))
}

/// Whether one scenario's effective tags (Feature + Rule + Scenario + Examples)
/// cover every selected tag, checked by reference. This mirrors
/// [`tags_have_all`] on the union built by [`effective_scenario_tags`] without
/// cloning any tag lists, which matters on the per-frame Explore filter path.
fn scenario_matches_filter(
    feature_tags: &[String],
    rule_tags: Option<&Vec<String>>,
    scenario: &BddScenario,
    selected: &BTreeSet<String>,
) -> bool {
    selected.iter().all(|wanted| {
        feature_tags.iter().any(|tag| tag == wanted)
            || rule_tags.is_some_and(|tags| tags.iter().any(|tag| tag == wanted))
            || scenario.tags.iter().any(|tag| tag == wanted)
            || scenario
                .examples
                .iter()
                .any(|table| table.tags.iter().any(|tag| tag == wanted))
    })
}

fn parse_file_tags(path: &Path) -> TagResult {
    let stamp = file_stamp(path);
    let info = crate::lazy_features::read_content(path)
        .ok()
        .map(|(feature, _)| FileTagInfo {
            pool: pool_tags(&feature),
            scenarios: effective_scenario_tags(&feature),
        });
    TagResult {
        path: path.to_path_buf(),
        info,
        stamp,
    }
}

enum TagWork {
    Check {
        path: PathBuf,
        known: Option<Option<Stamp>>,
    },
}

enum TagWorkerReply {
    Unchanged(PathBuf),
    Parsed(TagResult),
}

/// Progressive, cached tag index fed by a single background worker.
#[derive(Default)]
pub(crate) struct TagIndex {
    files: HashMap<PathBuf, FileTagInfo>,
    /// `None` means the path was attempted but metadata/stamp was unavailable.
    /// Presence still counts toward [`Self::is_complete`].
    stamps: HashMap<PathBuf, Option<Stamp>>,
    pool_counts: BTreeMap<String, usize>,
    revision: u64,
    work_tx: Option<Sender<TagWork>>,
    result_rx: Option<Receiver<TagWorkerReply>>,
    pending: HashSet<PathBuf>,
    rechecking: HashSet<PathBuf>,
    checked: HashSet<PathBuf>,
    last_lazy_key: Option<(u64, usize)>,
    last_check: Option<Instant>,
}

impl TagIndex {
    const CHECK_INTERVAL: Duration = Duration::from_millis(1500);

    fn start_worker(&mut self) {
        if self.work_tx.is_some() {
            return;
        }
        let (work_tx, work_rx) = mpsc::channel::<TagWork>();
        let (result_tx, result_rx) = mpsc::channel::<TagWorkerReply>();
        if std::thread::Builder::new()
            .name("feature-tags".into())
            .spawn(move || {
                while let Ok(work) = work_rx.recv() {
                    let TagWork::Check { path, known } = work;
                    let reply = if let Some(stored) = known
                        && file_stamp(&path) == stored
                    {
                        TagWorkerReply::Unchanged(path)
                    } else {
                        TagWorkerReply::Parsed(parse_file_tags(&path))
                    };
                    if result_tx.send(reply).is_err() {
                        break;
                    }
                }
            })
            .is_ok()
        {
            self.work_tx = Some(work_tx);
            self.result_rx = Some(result_rx);
        }
    }

    fn remove_file(&mut self, path: &Path) {
        if let Some(info) = self.files.remove(path) {
            for tag in info.pool {
                let empty = if let Some(count) = self.pool_counts.get_mut(&tag) {
                    *count -= 1;
                    *count == 0
                } else {
                    false
                };
                if empty {
                    self.pool_counts.remove(&tag);
                }
            }
        }
        self.stamps.remove(path);
        self.revision = self.revision.wrapping_add(1);
    }

    fn install(&mut self, result: TagResult) {
        self.remove_file(&result.path);
        // Always record the attempt so unreadable paths do not leave the
        // index permanently incomplete with a blank Features pane.
        self.stamps.insert(result.path.clone(), result.stamp);
        if let Some(info) = result.info {
            for tag in &info.pool {
                *self.pool_counts.entry(tag.clone()).or_insert(0) += 1;
            }
            self.files.insert(result.path, info);
        }
    }

    fn drain_results(&mut self) -> bool {
        let finished: Vec<TagWorkerReply> = self
            .result_rx
            .as_ref()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default();
        let mut changed = false;
        for reply in finished {
            match reply {
                TagWorkerReply::Unchanged(path) => {
                    self.pending.remove(&path);
                    self.rechecking.remove(&path);
                }
                TagWorkerReply::Parsed(result) => {
                    self.pending.remove(&result.path);
                    self.rechecking.remove(&result.path);
                    self.install(result);
                    changed = true;
                }
            }
        }
        changed
    }

    /// Returns whether the index needs to inspect the path list right now.
    ///
    /// In lazy-catalog mode, skips cloning or hashing `paths` completely until
    /// either the catalog revision changes or `CHECK_INTERVAL` elapses.
    pub(crate) fn poll_paths<'a, I>(
        &mut self,
        lazy_key: Option<(u64, usize)>,
        paths_iter: impl FnOnce() -> I,
    ) -> bool
    where
        I: Iterator<Item = &'a Path>,
    {
        let mut changed = self.drain_results();
        let now = Instant::now();
        let due = self
            .last_check
            .is_none_or(|at| now.duration_since(at) >= Self::CHECK_INTERVAL);
        if !due && lazy_key.is_some() && self.last_lazy_key == lazy_key {
            return changed;
        }
        let borrowed: Vec<&'a Path> = paths_iter().collect();
        let same_set = borrowed.len() == self.checked.len()
            && borrowed.iter().all(|path| self.checked.contains(*path));
        if !due && same_set {
            self.last_lazy_key = lazy_key;
            return changed;
        }
        self.last_check = Some(now);
        self.last_lazy_key = lazy_key;
        if !same_set {
            self.checked = borrowed.iter().map(|path| path.to_path_buf()).collect();
            let stale: Vec<_> = self
                .stamps
                .keys()
                .filter(|path| !self.checked.contains(*path))
                .cloned()
                .collect();
            for path in stale {
                self.remove_file(&path);
                changed = true;
            }
        }
        let mut needs: Vec<(PathBuf, Option<Option<Stamp>>, bool)> = Vec::new();
        for path in borrowed {
            if self.pending.contains(path) || self.rechecking.contains(path) {
                continue;
            }
            if let Some(stored) = self.stamps.get(path) {
                if due {
                    needs.push((path.to_path_buf(), Some(*stored), false));
                }
            } else {
                needs.push((path.to_path_buf(), None, true));
            }
        }
        if needs.is_empty() {
            return changed;
        }
        self.start_worker();
        if let Some(tx) = &self.work_tx {
            for (path, known, is_initial) in needs {
                if tx
                    .send(TagWork::Check {
                        path: path.clone(),
                        known,
                    })
                    .is_err()
                {
                    break;
                }
                if is_initial {
                    self.pending.insert(path);
                } else {
                    self.rechecking.insert(path);
                }
            }
        }
        changed
    }

    /// Bumped whenever the pool or any file projection changes.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Distinct tags in alphabetical order, with stable positions.
    pub(crate) fn all_tags(&self) -> Vec<String> {
        self.pool_counts.keys().cloned().collect()
    }

    /// Whether every known path has been parsed (used to avoid a false
    /// "no matches" message while the first pass is still in flight).
    pub(crate) fn is_complete(&self) -> bool {
        self.pending.is_empty()
            && self
                .checked
                .iter()
                .all(|path| self.stamps.contains_key(path))
    }

    /// A file survives the filter when at least one scenario carries every
    /// selected tag. Unparsed files are hidden until their result arrives.
    pub(crate) fn file_matches(&self, path: &Path, selected: &BTreeSet<String>) -> bool {
        if selected.is_empty() {
            return true;
        }
        self.files.get(path).is_some_and(|info| {
            info.scenarios
                .iter()
                .any(|tags| tags_have_all(tags, selected))
        })
    }
}

/// One tag's position in the wrapped logical layout.
#[derive(Clone, Copy)]
pub(crate) struct TagSlot {
    /// Index into [`TagIndex::all_tags`].
    pub index: usize,
    /// Wrapped line within the logical tag flow.
    pub line: usize,
    /// Column offset of the chip within that line.
    pub col: usize,
}

/// Selection, keyboard focus and per-frame layout of the tag strip.
#[derive(Default)]
pub(crate) struct FeatureTagFilter {
    /// Progressive disk-backed tag index for the Feature catalog.
    pub index: TagIndex,
    /// Tags currently ANDed into the Explore filter.
    pub selected: BTreeSet<String>,
    /// Whether keyboard focus is on the tag strip rather than the tree.
    pub focused: bool,
    /// Cursor index into the wrapped [`Self::slots`] list.
    pub cursor: usize,
    /// First visible logical line of the tag strip.
    pub scroll_line: usize,
    /// Hit-test area of the tag strip for the current frame.
    pub area: Option<Rect>,
    /// Wrapped chip positions for the current frame.
    pub slots: Vec<TagSlot>,
    /// Total wrapped lines in the tag flow.
    pub line_count: usize,
    /// Visible row budget reserved for the strip this frame.
    pub visible_rows: usize,
    /// Hit target for scrolling the strip up.
    pub up_hit: Option<Rect>,
    /// Hit target for scrolling the strip down.
    pub down_hit: Option<Rect>,
    /// Hit target for clearing every selected tag.
    pub clear_hit: Option<Rect>,
}

impl FeatureTagFilter {
    /// Clears per-frame hit targets before Explore is redrawn.
    pub(crate) fn begin_frame(&mut self) {
        self.area = None;
        self.slots.clear();
        self.line_count = 0;
        self.visible_rows = 0;
        self.up_hit = None;
        self.down_hit = None;
        self.clear_hit = None;
    }

    /// Whether at least one tag is selected (AND filter is live).
    pub(crate) fn active(&self) -> bool {
        !self.selected.is_empty()
    }
}

/// Stable accent color for a tag, shared by the chip and the title label.
pub(crate) fn tag_accent(tag: &str) -> Color {
    const PALETTE: [Color; 6] = [
        theme::PRIMARY,
        theme::ACCENT,
        theme::SUCCESS,
        theme::WARNING,
        theme::SECONDARY,
        theme::ERROR,
    ];
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in tag.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    PALETTE[(hash as usize) % PALETTE.len()]
}

impl App {
    /// Advances the background tag index; called once per event-loop frame.
    ///
    /// When the pool revision changes under an active filter, remaps the
    /// Explore selection so progressive parse results do not leave the cursor
    /// on a vanished row. Returns `true` when the tag index changed.
    pub(crate) fn poll_feature_tags(&mut self) -> bool {
        let before = self.feature_tags.index.revision();
        let had_filter = self.filter_active();
        if let Some(catalog) = &self.lazy_features {
            let lazy_key = Some((catalog.revision, catalog.paths.len()));
            self.feature_tags
                .index
                .poll_paths(lazy_key, || catalog.paths.iter().map(PathBuf::as_path));
        } else {
            self.feature_tags.index.poll_paths(None, || {
                self.project
                    .features
                    .iter()
                    .map(|feature| feature.file_path.as_path())
            });
        }
        if self.feature_tags.index.revision() == before {
            return false;
        }
        // Drop selections that left the pool once indexing has settled.
        if self.feature_tags.index.is_complete() {
            let pool: BTreeSet<String> = self.feature_tags.index.all_tags().into_iter().collect();
            self.feature_tags.selected.retain(|tag| pool.contains(tag));
        }
        if had_filter || self.filter_active() {
            self.after_feature_tag_change();
        }
        true
    }

    /// Whether the Explore tag AND-filter currently hides some Features.
    pub(crate) fn filter_active(&self) -> bool {
        self.feature_tags.active()
    }

    /// Whether `path` survives the active tag filter.
    ///
    /// Prefers the in-memory AST when the Feature is already loaded so unsaved
    /// edits stay consistent between the tree and the Scenario pane; falls
    /// back to the disk index otherwise.
    pub(crate) fn feature_path_matches_filter(&self, path: &Path) -> bool {
        if !self.filter_active() {
            return true;
        }
        if let Some(feature) = self
            .project
            .features
            .iter()
            .find(|feature| feature.file_path == path)
        {
            // Borrow-based scan: the first scenario whose effective tags cover
            // every selected tag wins, without cloning per-scenario tag lists.
            for rule in &feature.rules {
                for scenario in &rule.scenarios {
                    if scenario_matches_filter(
                        &feature.tags,
                        Some(&rule.tags),
                        scenario,
                        &self.feature_tags.selected,
                    ) {
                        return true;
                    }
                }
            }
            return feature.scenarios.iter().any(|scenario| {
                scenario_matches_filter(&feature.tags, None, scenario, &self.feature_tags.selected)
            });
        }
        self.feature_tags
            .index
            .file_matches(path, &self.feature_tags.selected)
    }

    /// Live scenarios shared by navigation and execution. Deleted rows are display-only.
    pub(crate) fn filtered_scenario_indices(&self, feature: &BddFeature) -> Vec<usize> {
        let requirement_filter = self.authoring_ui.requirement_filter.as_ref();
        let matching = requirement_filter.and_then(|filter| filter.get(&feature.file_path));
        let matches_requirement = |index: &usize| {
            requirement_filter.is_none() || matching.is_some_and(|set| set.contains(index))
        };
        let current_count = feature.scenario_count();
        if self.filter_active() {
            // Borrow-based filter: walk scenarios with their Rule context and
            // stable-sort by line number, matching the ordering
            // `effective_scenario_tags` produces, without cloning tag lists.
            let mut tagged: Vec<(usize, &BddScenario, Option<&Vec<String>>)> = Vec::new();
            for rule in &feature.rules {
                for scenario in &rule.scenarios {
                    tagged.push((scenario.line_number, scenario, Some(&rule.tags)));
                }
            }
            for scenario in &feature.scenarios {
                tagged.push((scenario.line_number, scenario, None));
            }
            tagged.sort_by_key(|(line, _, _)| *line);
            return tagged
                .into_iter()
                .enumerate()
                .filter(|(_, (_, scenario, rule_tags))| {
                    scenario_matches_filter(
                        &feature.tags,
                        *rule_tags,
                        scenario,
                        &self.feature_tags.selected,
                    )
                })
                .map(|(index, _)| index)
                .filter(matches_requirement)
                .collect();
        }
        (0..current_count).filter(matches_requirement).collect()
    }

    /// Scenario indices that Scenario-pane navigation may land on.
    ///
    /// For a deleted Feature those are HEAD scenarios. For a live Feature the
    /// tag filter restricts current AST indices; when the filter is off,
    /// HEAD-deleted scenarios follow as trailing indices so MoveUp/MoveDown
    /// still reaches them. An active filter hides deleted scenarios so Steps
    /// stay aligned with matching tags.
    pub(crate) fn explore_visible_scenario_indices(&self) -> Vec<usize> {
        if let Some(deleted_idx) = self.explore_selected_deleted_feature {
            let count = self
                .git_status
                .deleted
                .get(deleted_idx)
                .map(|view| view.deleted_scenarios().count())
                .unwrap_or(0);
            return (0..count).collect();
        }
        let Some(feature) = self.project.features.get(self.explore_selected_feature) else {
            return Vec::new();
        };
        if self.filter_active() || self.authoring_ui.requirement_filter.is_some() {
            return self.filtered_scenario_indices(feature);
        }
        let current_count = feature.scenario_count();
        let deleted_count = self
            .git_status
            .current_at(self.explore_selected_feature)
            .map(|view| view.deleted_scenarios().count())
            .unwrap_or(0);
        (0..current_count + deleted_count).collect()
    }

    /// Keyboard handling for the tag strip, before the shared keymap.
    pub(crate) fn handle_feature_tag_key(&mut self, event: KeyEvent) -> bool {
        if self.active_tab != MainTab::Explore {
            self.feature_tags.focused = false;
            return false;
        }
        if self.explore_edit_mode
            || self.explore_focus != ColumnFocus::Feature
            || self.pending_delete.is_some()
            || self.quit_pending_confirm
            || self.auth_panel_active
            || self.model_panel_active
            || self.session_panel_active
            || self.approval_panel_active
            || self.settings_panel_active
            || self.authoring_ui.requirement_picker_open
            || self.help_guide.active
            || self.agent_profile_panel_active
            || self.change_summary_visible
            || self.scenario_dropdown_open
            || self.step_keyword_picker.is_some()
            || self.step_input_active
            || self.generation_scope_prompt.is_some()
            || self.has_external_change_prompt()
            || self.has_agent_change_prompt()
            || self.has_acp_permission_prompt()
            || !matches!(
                self.project_switch.overlay,
                crate::project_context::SwitchOverlay::None
            )
            || self.workspace_panel.is_active()
            || self.dir_picker.is_active()
            || self.feature_browser.searching
        {
            return false;
        }

        // Ctrl+W j/k mirror the Ctrl+W h/l pane chord: j enters the tag
        // strip, k returns to the tree. Any other chord key clears the focus
        // and keeps its existing pane-navigation meaning.
        if self.pending_char == Some('w') {
            let plain = event.modifiers.is_empty()
                || event.modifiers == KeyModifiers::SHIFT
                || event.modifiers == KeyModifiers::CONTROL
                || event.modifiers == (KeyModifiers::CONTROL | KeyModifiers::SHIFT);
            if plain {
                match event.code {
                    KeyCode::Char('j' | 'J') | KeyCode::Down => {
                        self.pending_char = None;
                        self.enter_feature_tags();
                        return true;
                    }
                    KeyCode::Char('k' | 'K') | KeyCode::Up => {
                        self.pending_char = None;
                        self.feature_tags.focused = false;
                        return true;
                    }
                    _ => {}
                }
            }
            self.feature_tags.focused = false;
            return false;
        }

        // Esc ladder: search input, then selected tags, then tag-strip focus.
        if event.code == KeyCode::Esc {
            if !self.feature_browser.query.text().is_empty() {
                return false;
            }
            if self.feature_tags.active() {
                self.clear_feature_tags();
                return true;
            }
            if self.feature_tags.focused {
                self.feature_tags.focused = false;
                return true;
            }
            return false;
        }

        if !self.feature_tags.focused {
            return false;
        }

        // Consume both keys of gg so the global keymap cannot reinterpret the
        // second one as a first/last navigation of the tree.
        if self.pending_char == Some('g') {
            self.pending_char = None;
            if matches!(event.code, KeyCode::Char('g') | KeyCode::Char('G'))
                && event.modifiers.is_empty()
            {
                self.move_tag_cursor(0);
            }
            return true;
        }

        match (event.code, event.modifiers) {
            (KeyCode::Char('g'), KeyModifiers::NONE) => {
                self.pending_char = Some('g');
                true
            }
            (KeyCode::Char('G'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                self.move_tag_cursor(usize::MAX);
                true
            }
            (KeyCode::Char('h'), KeyModifiers::NONE) | (KeyCode::Left, _) => {
                self.step_tag_cursor(-1, 0);
                true
            }
            (KeyCode::Char('l'), KeyModifiers::NONE) | (KeyCode::Right, _) => {
                self.step_tag_cursor(1, 0);
                true
            }
            (KeyCode::Char('j'), KeyModifiers::NONE) | (KeyCode::Down, _) => {
                self.step_tag_cursor(0, 1);
                true
            }
            (KeyCode::Char('k'), KeyModifiers::NONE) | (KeyCode::Up, _) => {
                self.step_tag_cursor(0, -1);
                true
            }
            (KeyCode::Enter, _) | (KeyCode::Char(' '), KeyModifiers::NONE) => {
                self.toggle_feature_tag_at_cursor();
                true
            }
            (KeyCode::Char('/'), KeyModifiers::NONE) => {
                self.feature_tags.focused = false;
                false
            }
            _ => false,
        }
    }

    fn enter_feature_tags(&mut self) {
        if self.feature_tags.index.all_tags().is_empty() {
            return;
        }
        self.explore_focus = ColumnFocus::Feature;
        self.feature_tags.focused = true;
        self.feature_tags.cursor = 0;
        self.feature_tags.scroll_line = 0;
    }

    fn move_tag_cursor(&mut self, target: usize) {
        let len = self.feature_tags.slots.len();
        if len == 0 {
            return;
        }
        self.feature_tags.cursor = if target == usize::MAX {
            len - 1
        } else {
            target.min(len - 1)
        };
        self.reveal_tag_cursor();
    }

    fn step_tag_cursor(&mut self, dx: isize, dy: isize) {
        let Some(current) = self
            .feature_tags
            .slots
            .iter()
            .find(|slot| slot.index == self.feature_tags.cursor)
            .copied()
        else {
            self.move_tag_cursor(0);
            return;
        };
        // The top row of the tag strip is the tree's lower neighbour.
        if dy < 0 && current.line == 0 {
            self.feature_tags.focused = false;
            if let Some(last) = self.feature_browser_rows().len().checked_sub(1) {
                self.explore_set_feature_row(last);
            }
            return;
        }
        let target_line = current.line.saturating_add_signed(dy);
        let target = if dy == 0 {
            let index = self.feature_tags.cursor.saturating_add_signed(dx);
            self.feature_tags
                .slots
                .iter()
                .find(|slot| slot.index == index)
                .copied()
        } else {
            self.feature_tags
                .slots
                .iter()
                .filter(|slot| slot.line == target_line)
                .min_by_key(|slot| slot.col.abs_diff(current.col))
                .copied()
        };
        if let Some(slot) = target {
            self.feature_tags.cursor = slot.index;
            self.reveal_tag_cursor();
        }
    }

    fn reveal_tag_cursor(&mut self) {
        let Some(slot) = self
            .feature_tags
            .slots
            .iter()
            .find(|slot| slot.index == self.feature_tags.cursor)
            .copied()
        else {
            return;
        };
        let rows = self.feature_tags.visible_rows.max(1);
        if slot.line < self.feature_tags.scroll_line {
            self.feature_tags.scroll_line = slot.line;
        } else if slot.line >= self.feature_tags.scroll_line + rows {
            self.feature_tags.scroll_line = slot.line + 1 - rows;
        }
        let max = self.feature_tags.line_count.saturating_sub(rows);
        self.feature_tags.scroll_line = self.feature_tags.scroll_line.min(max);
    }

    fn toggle_feature_tag_at_cursor(&mut self) {
        let tags = self.feature_tags.index.all_tags();
        let Some(tag) = tags.get(self.feature_tags.cursor).cloned() else {
            return;
        };
        self.toggle_feature_tag(&tag);
    }

    /// Adds or removes one tag; multiple selections are ANDed.
    pub(crate) fn toggle_feature_tag(&mut self, tag: &str) {
        if !self.feature_tags.selected.remove(tag) {
            self.feature_tags.selected.insert(tag.to_string());
        }
        self.after_feature_tag_change();
    }

    /// Clears every selected tag and remaps the Explore selection.
    pub(crate) fn clear_feature_tags(&mut self) {
        self.feature_tags.selected.clear();
        self.after_feature_tag_change();
    }

    fn after_feature_tag_change(&mut self) {
        // Filter changes rebuild the tree; heal the cursor onto a still-visible row.
        if self.feature_browser_selected_row().is_none() && !self.feature_browser_rows().is_empty()
        {
            self.explore_set_feature_row(0);
        }
        self.normalize_explore_selection();
    }

    /// Wheel or arrow paging inside the tag strip.
    pub(crate) fn scroll_feature_tags(&mut self, down: bool, lines: usize) {
        let max = self
            .feature_tags
            .line_count
            .saturating_sub(self.feature_tags.visible_rows.max(1));
        self.feature_tags.scroll_line = if down {
            self.feature_tags.scroll_line.saturating_add(lines).min(max)
        } else {
            self.feature_tags.scroll_line.saturating_sub(lines)
        };
    }

    /// Enters the tag strip when the tree cursor walks past its last row.
    pub(crate) fn maybe_enter_feature_tags(&mut self) -> bool {
        if self.feature_tags.index.all_tags().is_empty() || self.feature_tags.focused {
            return false;
        }
        self.enter_feature_tags();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature() -> BddFeature {
        // Rule children must be indented deeper than the Rule header or the
        // parser treats them as top-level and drops Rule-scoped tags. Use a
        // raw string so line-continuation stripping cannot erase that indent.
        teshi_core::gherkin::parse_feature(
            r#"@file @smoke
Feature: Auth

  @rule
  Rule: Access

    @login @fast
    Scenario: Valid user
      Given a user

    @wip
    Scenario Outline: Reset
      Given a user
    @examples
    Examples: Cases
      | name |
      | a    |

  @logout
  Scenario: Locked account
    Given a user
"#,
            "auth.feature".into(),
        )
    }

    #[test]
    fn effective_tags_merge_file_rule_scenario_and_examples() {
        let effective = effective_scenario_tags(&feature());
        assert_eq!(effective.len(), 3);
        assert!(effective[0].contains(&"@file".to_string()));
        assert!(effective[0].contains(&"@rule".to_string()));
        assert!(effective[0].contains(&"@login".to_string()));
        assert!(effective[1].contains(&"@examples".to_string()));
        assert!(!effective[2].contains(&"@login".to_string()));
    }

    #[test]
    fn pool_excludes_teshi_tp_and_is_sorted() {
        let mut source = feature();
        source.tags.push("@teshi-tp:TP-12".into());
        let pool = pool_tags(&source);
        assert_eq!(
            pool,
            vec![
                "@examples",
                "@fast",
                "@file",
                "@login",
                "@logout",
                "@rule",
                "@smoke",
                "@wip"
            ]
        );
    }

    #[test]
    fn and_filter_requires_every_selected_tag_on_one_scenario() {
        let effective = effective_scenario_tags(&feature());
        let selected: BTreeSet<String> =
            ["@file", "@login"].iter().map(|s| s.to_string()).collect();
        assert!(tags_have_all(&effective[0], &selected));
        assert!(!tags_have_all(&effective[2], &selected));
        let mixed: BTreeSet<String> = ["@login", "@logout"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(!effective.iter().any(|tags| tags_have_all(tags, &mixed)));
    }

    /// Performance probe for the Explore tag-AND filter on a large Feature.
    /// Compares the borrow-based visible-index walk against the allocation
    /// path it replaced (`effective_scenario_tags` clone + `tags_have_all`),
    /// both of which run per frame while the filter is active.
    #[test]
    fn explore_tag_filter_perf_large_feature() {
        let mut content = String::from("@file\nFeature: Big\n");
        for i in 0..500 {
            content.push_str(&format!(
                "  @tag{}\n  Scenario: Scenario {i:03} with a deliberately long name\n    Given a step for {i}\n",
                i % 5
            ));
        }
        let mut app = App::from_args().expect("app init");
        app.project.features = vec![teshi_core::gherkin::parse_feature(
            &content,
            "big.feature".into(),
        )];
        app.feature_tags.selected = ["@file".to_string(), "@tag1".to_string()]
            .into_iter()
            .collect();
        assert!(app.filter_active());

        const CALLS: u32 = 300;
        let start = std::time::Instant::now();
        let mut matches = 0;
        for _ in 0..CALLS {
            matches += app.explore_visible_scenario_indices().len();
        }
        let borrow_based = start.elapsed() / CALLS;
        eprintln!(
            "tag-filter borrow-based: avg {borrow_based:?} per call ({matches} total matches)"
        );

        let feature = &app.project.features[0];
        let start = std::time::Instant::now();
        let mut old_matches = 0;
        for _ in 0..CALLS {
            let tags = effective_scenario_tags(feature);
            old_matches += tags
                .iter()
                .filter(|tags| tags_have_all(tags, &app.feature_tags.selected))
                .count();
        }
        let clone_based = start.elapsed() / CALLS;
        eprintln!("tag-filter clone-based baseline: avg {clone_based:?} per call");
        assert_eq!(matches, old_matches);
        assert!(
            borrow_based < clone_based,
            "borrow-based filter should beat the clone path: {borrow_based:?} vs {clone_based:?}"
        );
    }

    /// Performance probe for the lazy tag index on a tag-heavy project: 300
    /// feature files spread over 12 modules, each carrying 10–12 Feature-level
    /// tags drawn from a 200-tag pool that includes CJK namespaces. Measures
    /// the full background index build (the first frame cost users pay while
    /// the tag strip fills in) and the per-file AND filter the Features pane
    /// runs over every catalog row once chips are selected.
    #[test]
    fn explore_tag_index_and_multi_filter_perf() {
        const FILES: usize = 300;
        const POOL: usize = 200;
        let root = tempfile::tempdir().unwrap();
        let mut pool = Vec::new();
        for ns in [
            "domain",
            "team",
            "svc",
            "env",
            "release",
            "owner",
            "cap",
            "中文标签",
        ] {
            for k in 0..25 {
                pool.push(format!("@{ns}-{k:03}"));
            }
        }
        while pool.len() < POOL {
            pool.push(format!("@teshi-tp-{:04}", pool.len()));
        }
        pool.truncate(POOL);

        let mut paths = Vec::new();
        for i in 0..FILES {
            let dir = root.path().join(format!("module-{:02}", i % 12));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("tagged-{i:03}.feature"));
            let mut content = String::new();
            let mut tags = Vec::new();
            for j in 0..(10 + i % 3) {
                tags.push(pool[(i * 37 + j * 11) % POOL].clone());
            }
            content.push_str(&tags.join(" "));
            content.push_str("\nFeature: tagged service\n");
            for s in 0..5 {
                content.push_str(&format!(
                    "  Scenario: scenario {s} with a deliberately long name\n    Given a step\n"
                ));
            }
            std::fs::write(&path, content).unwrap();
            paths.push(path);
        }

        let mut app = App::from_args().expect("app init");
        app.project.root_dir = root.path().to_path_buf();
        let index = &mut app.feature_tags.index;
        let start = std::time::Instant::now();
        let deadline = start + std::time::Duration::from_secs(15);
        loop {
            index.poll_paths(None, || paths.iter().map(PathBuf::as_path));
            if index.is_complete() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "tag index build stalled before completion"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let build = start.elapsed();
        let unique = index.all_tags().len();
        assert_eq!(unique, POOL, "pool counts lost tags during the build");

        // Multi-tag AND filter across every file: what the pane pays per
        // frame while chips are selected, once per catalog row.
        // File 0 draws pool indices 0, 11, 22, 33, …, 99, so these three
        // tags are guaranteed to co-occur and the AND filter has real work.
        let selected: BTreeSet<String> = ["@domain-000", "@team-008", "@svc-005"]
            .into_iter()
            .map(String::from)
            .collect();
        const ROUNDS: u32 = 100;
        let fstart = std::time::Instant::now();
        let mut matches = 0;
        for _ in 0..ROUNDS {
            for path in &paths {
                matches += index.file_matches(path, &selected) as usize;
            }
        }
        let filter_avg = fstart.elapsed() / (ROUNDS * FILES as u32);
        eprintln!(
            "tag-index-perf: {FILES} files, {unique} tags, build took {build:?}, multi-filter avg {filter_avg:?}"
        );
        assert!(
            build < std::time::Duration::from_secs(10),
            "tag index build regressed: {build:?}"
        );
        assert!(matches > 0, "selected tags never match any file");
        assert!(
            filter_avg < std::time::Duration::from_micros(500),
            "multi-tag filter regressed: {filter_avg:?} per file"
        );
    }
}
