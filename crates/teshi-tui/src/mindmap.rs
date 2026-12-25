//! MindMap TreeItem rendering and TreeState management.
//!
//! Wraps `teshi_core::mindmap::MindMapIndex` (domain data) with TUI-specific
//! `TreeItem` construction, highlight/filter application, and `TreeState` helpers.

use std::collections::{HashMap, HashSet};

use crate::{highlight, theme};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Span, Text as TuiText};
use tui_tree_widget::{Flattened, TreeItem};

// ── Re-exports from core ──────────────────────────────────────────────
pub use teshi_core::mindmap::{
    HighlightCategory, HighlightRule, LocationContext, MatchCondition, MindMapContext,
    MindMapFilter, NodeLocation, evaluate_condition, find_closest_node, matches_filter,
    node_id_to_path, parse_color,
};

/// Build a TUI [`MindMapIndex`] from a parsed project.
/// Wraps the core `build_index` with TreeItem construction.
pub fn build_index(project: &teshi_core::gherkin::BddProject) -> MindMapIndex {
    build_index_where(project, |_, _| true)
}

/// Build a TUI [`MindMapIndex`] from scenarios accepted by `include`.
/// Wraps the core `build_index_where` with TreeItem construction.
pub fn build_index_where(
    project: &teshi_core::gherkin::BddProject,
    include: impl Fn(&std::path::Path, usize) -> bool,
) -> MindMapIndex {
    let mut index = MindMapIndex::new(teshi_core::mindmap::build_index_where(project, include));
    index.base_styles = index
        .node_locations
        .iter()
        .map(|(id, locations)| {
            let style = if id == "root" {
                Style::default().fg(theme::FG).add_modifier(Modifier::BOLD)
            } else if locations
                .iter()
                .any(|loc| loc.context == LocationContext::Background)
            {
                Style::default().fg(theme::SECONDARY)
            } else {
                locations
                    .first()
                    .and_then(|loc| {
                        let LocationContext::Scenario(scenario_idx) = loc.context else {
                            return None;
                        };
                        let steps = &project
                            .features
                            .get(loc.feature_idx)?
                            .scenario_at(scenario_idx)?
                            .steps;
                        let step = steps.get(loc.step_idx)?;
                        use teshi_core::gherkin_lang::StepKeywordType;
                        use teshi_core::highlight::HighlightKind;
                        let keyword = if matches!(
                            step.keyword_type,
                            StepKeywordType::And | StepKeywordType::But
                        ) {
                            steps[..loc.step_idx]
                                .iter()
                                .rev()
                                .find(|step| {
                                    matches!(
                                        step.keyword_type,
                                        StepKeywordType::Given
                                            | StepKeywordType::When
                                            | StepKeywordType::Then
                                    )
                                })
                                .map(|step| step.keyword_type)
                                .unwrap_or(step.keyword_type)
                        } else {
                            step.keyword_type
                        };
                        Some(highlight::kind_to_style(match keyword {
                            StepKeywordType::Given => HighlightKind::Given,
                            StepKeywordType::When => HighlightKind::When,
                            StepKeywordType::Then => HighlightKind::Then,
                            StepKeywordType::And | StepKeywordType::But => HighlightKind::AndBut,
                        }))
                    })
                    .unwrap_or_else(|| Style::default().fg(theme::FG))
            };
            (id.clone(), style)
        })
        .collect();
    index
}

// ── TUI wrapper around core MindMapIndex ─────────────────────────────

/// Wraps the core `MindMapIndex` with TUI `TreeItem`s for rendering.
pub struct MindMapIndex {
    pub inner: teshi_core::mindmap::MindMapIndex,
    pub items: Vec<TreeItem<'static, String>>,
    base_styles: HashMap<String, Style>,
    /// Captures per `(feature index, scenario index)` for the tree marker.
    captured_scenarios: HashMap<(usize, usize), usize>,
    /// Cached label-rule highlight colors, rebuilt only when rules/structure change.
    label_colors: HashMap<String, Color>,
    /// Cached per-node capture counts, rebuilt only when captures/structure change.
    node_captures: HashMap<String, usize>,
    /// True when the active filter matched zero nodes and a synthetic root placeholder is shown.
    empty_filter_fallback: bool,
    /// Monotonic version incremented whenever `items` or filter/captures change.
    structure_version: u64,
    /// Currently selected node ID for O(depth) semantic category styling.
    selected_highlight_id: Option<String>,
    /// Ancestor chain (including self) of `selected_highlight_id`.
    selected_highlight_path: Vec<String>,
    /// Direct parent of `selected_highlight_id` for O(1) sibling detection.
    selected_highlight_parent: Option<String>,
}

impl std::ops::Deref for MindMapIndex {
    type Target = teshi_core::mindmap::MindMapIndex;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl std::ops::DerefMut for MindMapIndex {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl MindMapIndex {
    /// Wrap a core index; caller must call `rebuild_items` afterwards.
    pub fn new(inner: teshi_core::mindmap::MindMapIndex) -> Self {
        Self {
            inner,
            items: Vec::new(),
            base_styles: HashMap::new(),
            captured_scenarios: HashMap::new(),
            label_colors: HashMap::new(),
            node_captures: HashMap::new(),
            empty_filter_fallback: false,
            structure_version: 0,
            selected_highlight_id: None,
            selected_highlight_path: Vec::new(),
            selected_highlight_parent: None,
        }
    }

    /// Records which scenarios have saved captures and rebuilds tree items.
    ///
    /// Nodes belonging to a captured scenario gain a `●N` marker showing how
    /// many step images the newest run holds.
    pub fn set_captured_scenarios(&mut self, captured: HashMap<(usize, usize), usize>) {
        if self.captured_scenarios == captured {
            return;
        }
        self.captured_scenarios = captured;
        self.rebuild_items();
    }

    // ── Highlight methods ──────────────────────────────────────────

    /// Replace active highlights with `rules` and rebuild tree items.
    pub fn apply_highlights(&mut self, rules: Vec<HighlightRule>) {
        self.highlights = rules;
        self.rebuild_items();
    }

    /// Remove all highlights and rebuild tree items.
    pub fn clear_highlights(&mut self) {
        self.highlights.clear();
        self.rebuild_items();
    }

    /// Whether any highlight rules are active.
    pub fn has_active_highlights(&self) -> bool {
        !self.highlights.is_empty()
    }

    // ── Filter methods ─────────────────────────────────────────────

    /// Set the active filter and rebuild tree items.
    pub fn apply_filter(&mut self, filter: MindMapFilter) {
        self.filter = Some(filter);
        self.rebuild_items();
    }

    /// Remove the active filter and rebuild tree items.
    pub fn clear_filter(&mut self) {
        self.filter = None;
        self.rebuild_items();
    }

    /// Whether a filter is currently active.
    pub fn has_active_filter(&self) -> bool {
        self.filter.is_some()
    }

    // ── Highlight category methods ─────────────────────────────────

    /// Updates the active selection used for O(depth) semantic node styling
    /// during viewport rendering, without rebuilding the tree or its maps.
    pub fn apply_highlight_categories(&mut self, selected_id: &str) {
        if self.selected_highlight_id.as_deref() == Some(selected_id) {
            return;
        }
        self.selected_highlight_id = Some(selected_id.to_owned());
        self.selected_highlight_path = self
            .inner
            .node_paths
            .get(selected_id)
            .cloned()
            .unwrap_or_default();
        self.selected_highlight_parent = self.inner.parent_map.get(selected_id).cloned();
    }

    /// Computes the semantic style for one visible node in O(depth) time.
    pub(crate) fn node_style(&self, id: &str, path: &[String]) -> Style {
        if let Some(&color) = self.label_colors.get(id) {
            return Style::default().fg(color);
        }
        let Some(selected_id) = self.selected_highlight_id.as_deref() else {
            return self.base_styles.get(id).copied().unwrap_or_default();
        };
        if id == selected_id {
            return self.base_styles.get(id).copied().unwrap_or_default();
        }
        if self
            .selected_highlight_path
            .iter()
            .any(|ancestor| ancestor == id)
        {
            return Style::default().fg(theme::PRIMARY);
        }
        if let Some(sel_parent) = self.selected_highlight_parent.as_deref()
            && self.inner.parent_map.get(id).map(String::as_str) == Some(sel_parent)
        {
            return self.base_styles.get(id).copied().unwrap_or_default();
        }
        if path.iter().any(|ancestor| ancestor == selected_id) {
            return Style::default().fg(theme::SUCCESS);
        }
        Style::default()
            .fg(theme::MUTED)
            .add_modifier(Modifier::DIM)
    }

    // ── Internal rebuild ───────────────────────────────────────────

    fn rebuild_items(&mut self) {
        let inner = &mut self.inner;
        let label_colors = build_label_colors(&inner.highlights, &inner.node_labels);
        let root_label = inner.node_labels.get("root").cloned().unwrap_or_default();
        let mut next_id = 0usize;
        inner.parent_map.clear();
        inner.children_map.clear();
        self.node_captures.clear();
        let mut ctx = BuildItemsCtx {
            arena: &inner.arena,
            root_label: &root_label,
            next_id: &mut next_id,
            node_paths: &mut inner.node_paths,
            node_locations: &mut inner.node_locations,
            node_labels: &mut inner.node_labels,
            label_colors: &label_colors,
            node_categories: &inner.node_categories,
            base_styles: &self.base_styles,
            captured: &self.captured_scenarios,
            node_captures: &mut self.node_captures,
            filter: &inner.filter,
            parent_map: &mut inner.parent_map,
            children_map: &mut inner.children_map,
        };
        let built = build_items(0, &mut ctx, &[]);
        self.empty_filter_fallback = built.is_none();
        let root_item =
            built.unwrap_or_else(|| TreeItem::new_leaf("root".to_string(), "(no matching nodes)"));
        self.items = vec![root_item];
        self.label_colors = label_colors;
        self.structure_version = self.structure_version.wrapping_add(1);
        // Refresh cached selection path/parent if the structure changed.
        if let Some(sel_id) = self.selected_highlight_id.clone() {
            self.selected_highlight_path = self
                .inner
                .node_paths
                .get(&sel_id)
                .cloned()
                .unwrap_or_default();
            self.selected_highlight_parent = self.inner.parent_map.get(&sel_id).cloned();
        }
    }
}

/// Build a cached map from node label to highlight color.
/// First matching rule wins.
fn build_label_colors(
    rules: &[HighlightRule],
    node_labels: &HashMap<String, String>,
) -> HashMap<String, Color> {
    let mut map = HashMap::new();
    for (id, label) in node_labels {
        for rule in rules {
            if evaluate_condition(&rule.condition, label) {
                map.insert(id.clone(), theme::highlight_color(rule.color));
                break;
            }
        }
    }
    map
}

/// Mutable state shared while converting the trie arena into `TreeItem`s.
struct BuildItemsCtx<'a> {
    arena: &'a [teshi_core::mindmap::TrieNode],
    root_label: &'a str,
    next_id: &'a mut usize,
    node_paths: &'a mut HashMap<String, Vec<String>>,
    node_locations: &'a mut HashMap<String, Vec<NodeLocation>>,
    node_labels: &'a mut HashMap<String, String>,
    label_colors: &'a HashMap<String, Color>,
    node_categories: &'a HashMap<String, HighlightCategory>,
    base_styles: &'a HashMap<String, Style>,
    captured: &'a HashMap<(usize, usize), usize>,
    node_captures: &'a mut HashMap<String, usize>,
    filter: &'a Option<MindMapFilter>,
    parent_map: &'a mut HashMap<String, String>,
    children_map: &'a mut HashMap<String, Vec<String>>,
}

fn build_items(
    node_idx: usize,
    ctx: &mut BuildItemsCtx<'_>,
    parent_path: &[String],
) -> Option<TreeItem<'static, String>> {
    let id = if node_idx == 0 {
        "root".to_string()
    } else {
        *ctx.next_id += 1;
        format!("node-{}", *ctx.next_id)
    };

    let mut path = parent_path.to_vec();
    path.push(id.clone());
    ctx.node_paths.insert(id.clone(), path.clone());
    ctx.node_locations
        .insert(id.clone(), ctx.arena[node_idx].locations.clone());

    if let Some(parent_id) = parent_path.last() {
        ctx.parent_map.insert(id.clone(), parent_id.clone());
        ctx.children_map
            .entry(parent_id.clone())
            .or_default()
            .push(id.clone());
    }

    let label = if node_idx == 0 {
        ctx.root_label.to_string()
    } else {
        ctx.arena[node_idx].label.clone()
    };
    ctx.node_labels.insert(id.clone(), label.clone());
    let captures = ctx.arena[node_idx]
        .locations
        .iter()
        .filter_map(|loc| match loc.context {
            LocationContext::Scenario(index) => {
                ctx.captured.get(&(loc.feature_idx, index)).copied()
            }
            LocationContext::Background => None,
        })
        .max()
        .unwrap_or(0);
    if captures > 0 {
        ctx.node_captures.insert(id.clone(), captures);
    }

    let mut children: Vec<TreeItem<'static, String>> = Vec::new();
    for &child_idx in &ctx.arena[node_idx].children {
        if let Some(child_item) = build_items(child_idx, ctx, &path) {
            children.push(child_item);
        }
    }

    // Filtering: skip this node if it doesn't match and has no matching descendants
    if let Some(filter) = ctx.filter.as_ref() {
        let self_matches = matches_filter(filter, &label);
        let has_matching_children = !children.is_empty();
        if !self_matches && !has_matching_children {
            return None;
        }
    }

    // Apply semantic styling based on node category
    let style = if let Some(&color) = ctx.label_colors.get(&id) {
        Style::default().fg(color)
    } else {
        match ctx.node_categories.get(&id) {
            Some(HighlightCategory::Selected) => {
                ctx.base_styles.get(&id).copied().unwrap_or_default()
            }
            Some(HighlightCategory::Ancestor) => Style::default().fg(theme::PRIMARY),
            Some(HighlightCategory::Descendant) => Style::default().fg(theme::SUCCESS),
            Some(HighlightCategory::Sibling) | None => {
                ctx.base_styles.get(&id).copied().unwrap_or_default()
            }
            Some(HighlightCategory::GrayedOut) => Style::default()
                .fg(theme::MUTED)
                .add_modifier(Modifier::DIM),
        }
    };
    let mut spans = vec![Span::styled(label, style)];
    if captures > 0 {
        spans.push(Span::styled(
            format!(" ●{captures}"),
            Style::default()
                .fg(theme::SUCCESS)
                .add_modifier(Modifier::DIM),
        ));
    }
    let label_text = TuiText::from(ratatui::text::Line::from(spans));

    TreeItem::new(id, label_text, children).ok()
}

// ── Cached virtualized MindMap TreeState ──────────────────────────────

/// Cached flattened row for O(1) navigation and viewport-only rendering.
#[derive(Debug, Clone)]
struct VisibleTreeRow {
    id: String,
    path: Vec<String>,
    depth: usize,
    has_children: bool,
    is_opened: bool,
    captures: usize,
}

/// Drop-in cached tree state for the MindMap panel that avoids cloning every
/// visible identifier path on every render or navigation keypress.
#[derive(Debug, Default)]
pub struct TreeState<Identifier = String> {
    offset: usize,
    opened: HashSet<Vec<Identifier>>,
    opened_version: u64,
    selected: Vec<Identifier>,
    ensure_selected_in_view_on_next_render: bool,
    last_area: Rect,
    visible_rows: Vec<VisibleTreeRow>,
    cached_versions: Option<(u64, u64)>,
    selected_idx_cache: Option<usize>,
    last_rendered_rows: Vec<(u16, usize)>,
}

impl TreeState<String> {
    /// Current vertical scroll offset (first visible row index).
    #[must_use]
    pub const fn get_offset(&self) -> usize {
        self.offset
    }

    /// Set of currently expanded node identifier paths.
    #[must_use]
    pub const fn opened(&self) -> &HashSet<Vec<String>> {
        &self.opened
    }

    /// Identifier path of the currently selected node.
    #[must_use]
    pub fn selected(&self) -> &[String] {
        &self.selected
    }

    /// Compatibility wrapper returning flattened `tui-tree-widget` rows.
    #[must_use]
    pub fn flatten<'a>(&self, items: &'a [TreeItem<'a, String>]) -> Vec<Flattened<'a, String>> {
        let mut temp = tui_tree_widget::TreeState::default();
        for path in &self.opened {
            temp.open(path.clone());
        }
        temp.flatten(items)
    }

    /// Total number of flattened visible rows currently cached.
    #[must_use]
    pub const fn visible_row_count(&self) -> usize {
        self.visible_rows.len()
    }

    /// Rebuilds the cached flattened visible row vector only when the tree
    /// structure or expanded set changed.
    pub(crate) fn sync_visible_rows(&mut self, index: &MindMapIndex) {
        let target = (index.structure_version, self.opened_version);
        if self.cached_versions == Some(target) {
            return;
        }
        self.visible_rows.clear();
        let mut path_buf: Vec<String> = Vec::new();
        collect_visible_rows(
            &index.items,
            &self.opened,
            &index.node_captures,
            0,
            &mut path_buf,
            &mut self.visible_rows,
        );
        self.cached_versions = Some(target);
        self.selected_idx_cache = if self.selected.is_empty() {
            None
        } else {
            self.visible_rows
                .iter()
                .position(|row| row.path == self.selected)
        };
    }

    fn selected_index(&mut self) -> Option<usize> {
        if self.selected.is_empty() {
            self.selected_idx_cache = None;
            return None;
        }
        if let Some(idx) = self.selected_idx_cache
            && self
                .visible_rows
                .get(idx)
                .is_some_and(|row| row.path == self.selected)
        {
            return Some(idx);
        }
        let found = self
            .visible_rows
            .iter()
            .position(|row| row.path == self.selected);
        self.selected_idx_cache = found;
        found
    }

    /// Selects `identifier` and schedules scrolling it into view on next render.
    pub fn select(&mut self, identifier: Vec<String>) -> bool {
        self.ensure_selected_in_view_on_next_render = true;
        let changed = self.selected != identifier;
        self.selected = identifier;
        if changed {
            self.selected_idx_cache = None;
        }
        changed
    }

    fn select_row_index(&mut self, idx: usize) -> bool {
        self.ensure_selected_in_view_on_next_render = true;
        let Some(row) = self.visible_rows.get(idx) else {
            let changed = !self.selected.is_empty();
            self.selected.clear();
            self.selected_idx_cache = None;
            return changed;
        };
        let changed = self.selected != row.path;
        if changed {
            self.selected.clone_from(&row.path);
        }
        self.selected_idx_cache = Some(idx);
        changed
    }

    /// Opens a tree node path.
    pub fn open(&mut self, identifier: Vec<String>) -> bool {
        if identifier.is_empty() {
            false
        } else if self.opened.insert(identifier) {
            self.opened_version = self.opened_version.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Closes a tree node path.
    #[allow(dead_code)]
    pub fn close(&mut self, identifier: &[String]) -> bool {
        if self.opened.remove(identifier) {
            self.opened_version = self.opened_version.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Toggles the open/closed state of the currently selected node.
    pub fn toggle_selected(&mut self) -> bool {
        if self.selected.is_empty() {
            return false;
        }
        self.ensure_selected_in_view_on_next_render = true;
        if self.opened.remove(&self.selected) {
            self.opened_version = self.opened_version.wrapping_add(1);
            return true;
        }
        self.open(self.selected.clone())
    }

    /// Selects the first visible row.
    pub fn select_first(&mut self) -> bool {
        if self.visible_rows.is_empty() {
            return self.select(Vec::new());
        }
        self.select_row_index(0)
    }

    /// Selects the last visible row.
    pub fn select_last(&mut self) -> bool {
        let last = self.visible_rows.len().saturating_sub(1);
        if self.visible_rows.is_empty() {
            return self.select(Vec::new());
        }
        self.select_row_index(last)
    }

    /// Moves selection up by one visible row in O(1) amortized time.
    pub fn key_up(&mut self) -> bool {
        if self.visible_rows.is_empty() {
            return false;
        }
        let max_idx = self.visible_rows.len().saturating_sub(1);
        let next = self
            .selected_index()
            .map_or(max_idx, |current| current.saturating_sub(1))
            .min(max_idx);
        self.select_row_index(next)
    }

    /// Moves selection down by one visible row in O(1) amortized time.
    pub fn key_down(&mut self) -> bool {
        if self.visible_rows.is_empty() {
            return false;
        }
        let max_idx = self.visible_rows.len().saturating_sub(1);
        let next = self
            .selected_index()
            .map_or(0, |current| current.saturating_add(1))
            .min(max_idx);
        self.select_row_index(next)
    }

    /// Closes the selected node if open, otherwise moves to its parent.
    pub fn key_left(&mut self) -> bool {
        self.ensure_selected_in_view_on_next_render = true;
        if self.opened.remove(&self.selected) {
            self.opened_version = self.opened_version.wrapping_add(1);
            return true;
        }
        let popped = self.selected.pop();
        if popped.is_some() {
            self.selected_idx_cache = None;
            true
        } else {
            false
        }
    }

    /// Opens the currently selected node.
    pub fn key_right(&mut self) -> bool {
        if self.selected.is_empty() {
            false
        } else {
            self.ensure_selected_in_view_on_next_render = true;
            self.open(self.selected.clone())
        }
    }

    /// Scrolls the viewport up by `lines`.
    pub fn scroll_up(&mut self, lines: usize) -> bool {
        let before = self.offset;
        self.offset = self.offset.saturating_sub(lines);
        before != self.offset
    }

    /// Scrolls the viewport down by `lines`.
    pub fn scroll_down(&mut self, lines: usize) -> bool {
        let before = self.offset;
        let max_idx = self.visible_rows.len().saturating_sub(1);
        self.offset = self.offset.saturating_add(lines).min(max_idx);
        before != self.offset
    }

    /// Handles a mouse click at `position`, selecting or toggling the clicked row.
    pub fn click_at(&mut self, position: Position) -> bool {
        if !self.last_area.contains(position) {
            return false;
        }
        let Some(&(_, row_idx)) = self
            .last_rendered_rows
            .iter()
            .rev()
            .find(|(y, _)| position.y >= *y)
        else {
            return false;
        };
        let Some(row) = self.visible_rows.get(row_idx) else {
            return false;
        };
        if row.path == self.selected {
            self.toggle_selected()
        } else {
            self.select_row_index(row_idx)
        }
    }

    /// Renders only the rows overlapping `area` directly into `buf` and returns
    /// the total number of flattened visible rows.
    pub(crate) fn render(
        &mut self,
        index: &MindMapIndex,
        area: Rect,
        buf: &mut Buffer,
        highlight_style: Style,
    ) -> usize {
        self.sync_visible_rows(index);
        self.last_area = area;
        self.last_rendered_rows.clear();
        let total = self.visible_rows.len();
        if area.width == 0 || area.height == 0 || total == 0 {
            return total;
        }
        let max_idx = total - 1;
        let available_height = area.height as usize;
        let ensure_index_in_view =
            if self.ensure_selected_in_view_on_next_render && !self.selected.is_empty() {
                self.selected_index()
            } else {
                None
            };
        let mut start = self.offset.min(max_idx);
        if let Some(sel) = ensure_index_in_view {
            if sel < start {
                start = sel;
            } else if sel >= start.saturating_add(available_height) {
                start = sel + 1 - available_height;
            }
        }
        self.offset = start;
        self.ensure_selected_in_view_on_next_render = false;

        let end = start.saturating_add(available_height).min(total);
        let default_style = Style::default();
        let capture_style = Style::default()
            .fg(theme::SUCCESS)
            .add_modifier(Modifier::DIM);
        for (rel_y, row_idx) in (start..end).enumerate() {
            let row = &self.visible_rows[row_idx];
            let y = area.y + rel_y as u16;
            let row_area = Rect::new(area.x, y, area.width, 1);
            let indent_cols = row.depth.saturating_mul(2);
            let indent_max = (area.width as usize).min(indent_cols);
            let (after_indent_x, _) = if indent_max > 0 {
                buf.set_stringn(
                    area.x,
                    y,
                    theme::spaces_cow(indent_max),
                    indent_max,
                    default_style,
                )
            } else {
                (area.x, y)
            };
            let symbol = if !row.has_children {
                "  "
            } else if row.is_opened {
                "\u{25bc} "
            } else {
                "\u{25b6} "
            };
            let rem = area.right().saturating_sub(after_indent_x) as usize;
            let (after_sym_x, _) = if rem > 0 {
                buf.set_stringn(after_indent_x, y, symbol, rem, default_style)
            } else {
                (after_indent_x, y)
            };
            let label = if index.empty_filter_fallback && row.id == "root" {
                "(no matching nodes)"
            } else {
                index
                    .inner
                    .node_labels
                    .get(&row.id)
                    .map(String::as_str)
                    .unwrap_or("")
            };
            let style = index.node_style(&row.id, &row.path);
            let label_rem = area.right().saturating_sub(after_sym_x) as usize;
            let (after_label_x, _) = if label_rem > 0 {
                buf.set_stringn(after_sym_x, y, label, label_rem, style)
            } else {
                (after_sym_x, y)
            };
            if row.captures > 0 {
                let cap_rem = area.right().saturating_sub(after_label_x) as usize;
                if cap_rem > 0 {
                    let mut badge = [0u8; 24];
                    let badge_str = format_capture_badge(row.captures, &mut badge);
                    buf.set_stringn(after_label_x, y, badge_str, cap_rem, capture_style);
                }
            }
            if row.path == self.selected {
                buf.set_style(row_area, highlight_style);
            }
            self.last_rendered_rows.push((y, row_idx));
        }
        total
    }
}

fn format_capture_badge(captures: usize, buf: &mut [u8; 24]) -> &str {
    // " ●" is 4 UTF-8 bytes (0x20, 0xE2, 0x97, 0x8F) followed by up to 20 decimal digits.
    let prefix = " ●".as_bytes();
    buf[..prefix.len()].copy_from_slice(prefix);
    let mut pos = prefix.len();
    let mut digits = [0u8; 20];
    let mut n = captures;
    let mut dlen = 0;
    if n == 0 {
        digits[0] = b'0';
        dlen = 1;
    } else {
        while n > 0 {
            digits[dlen] = b'0' + (n % 10) as u8;
            n /= 10;
            dlen += 1;
        }
    }
    while dlen > 0 {
        dlen -= 1;
        buf[pos] = digits[dlen];
        pos += 1;
    }
    std::str::from_utf8(&buf[..pos]).unwrap_or(" ●")
}

fn collect_visible_rows(
    items: &[TreeItem<'static, String>],
    opened: &HashSet<Vec<String>>,
    node_captures: &HashMap<String, usize>,
    depth: usize,
    path_buf: &mut Vec<String>,
    out: &mut Vec<VisibleTreeRow>,
) {
    for item in items {
        let id = item.identifier();
        path_buf.push(id.clone());
        let has_children = !item.children().is_empty();
        let is_opened = has_children && opened.contains(path_buf.as_slice());
        out.push(VisibleTreeRow {
            id: id.clone(),
            path: path_buf.clone(),
            depth,
            has_children,
            is_opened,
            captures: node_captures.get(id).copied().unwrap_or(0),
        });
        if is_opened {
            collect_visible_rows(
                item.children(),
                opened,
                node_captures,
                depth + 1,
                path_buf,
                out,
            );
        }
        path_buf.pop();
    }
}

// ── TreeState helpers ─────────────────────────────────────────────────

/// Creates a [`TreeState`] with all nodes collapsed; only root is selected.
/// Also rebuilds tree items for the index.
pub fn init_tree_state(index: &mut MindMapIndex) -> TreeState<String> {
    index.rebuild_items();
    let mut state = TreeState::default();
    state.select(vec!["root".to_string()]);
    state.sync_visible_rows(index);
    state
}

/// Returns the last identifier in the current selection path (selected node's own ID).
pub fn selected_node_id(state: &TreeState<String>) -> Option<&str> {
    state.selected().last().map(|s| s.as_str())
}

/// Extracts [`MindMapContext`] for the currently selected node in `state`.
pub fn selected_node_context(
    state: &TreeState<String>,
    index: &MindMapIndex,
) -> Option<MindMapContext> {
    let id = selected_node_id(state)?;
    let path_ids = index.path_for(id)?;
    let locations = index.locations_for(id).unwrap_or(&[]);
    let path_labels: Vec<String> = path_ids
        .iter()
        .map(|pid| index.label_for(pid).cloned().unwrap_or_default())
        .collect();
    let step_text = path_labels.last().cloned().unwrap_or_default();
    Some(MindMapContext {
        step_text,
        path_labels,
        location_count: locations.len(),
    })
}

// ── Tests ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use super::{MindMapIndex, build_index, init_tree_state, selected_node_context};
    use teshi_core::gherkin::{self, BddProject};

    fn sample_project() -> BddProject {
        let content = "\
Feature: F
  Scenario: S1
    Given a
    When b
    Then c
  Scenario: S2
    Given a
    When d
";
        let feature = gherkin::parse_feature(content, PathBuf::from("sample.feature"));
        BddProject {
            root_dir: PathBuf::from("."),
            features: vec![feature],
        }
    }

    #[test]
    fn test_base_palette_preserves_step_trie_and_continuation_inheritance() {
        let feature = gherkin::parse_feature(
            "Feature: F\n  Background:\n    Given setup\n  Scenario: One\n    When action\n    And continuation\n    Then result\n  Scenario: Two\n    Given action\n    Then result\n",
            PathBuf::from("palette.feature"),
        );
        let project = BddProject {
            root_dir: PathBuf::from("palette"),
            features: vec![feature],
        };
        let mut index = build_index(&project);
        let labels = index.node_labels.clone();
        let _ = init_tree_state(&mut index);
        assert_eq!(
            index.node_labels, labels,
            "styling must preserve every node id and label"
        );
        assert!(
            index
                .node_labels
                .values()
                .all(|label| !label.contains("Given") && !label.contains("Scenario:"))
        );
        assert_eq!(index.base_styles["root"].fg, Some(crate::theme::FG));
        assert!(
            index.base_styles["root"]
                .add_modifier
                .contains(ratatui::style::Modifier::BOLD)
        );
        for (id, label) in &index.node_labels {
            let expected = match label.trim_start_matches("(BG) ") {
                "setup" => Some(crate::theme::SECONDARY),
                "action" | "continuation" => Some(crate::theme::WARNING),
                "result" => Some(crate::theme::SUCCESS),
                _ => continue,
            };
            assert_eq!(index.base_styles[id].fg, expected, "node {label}");
        }
    }

    fn build_tui_index(project: &BddProject) -> MindMapIndex {
        build_index(project)
    }

    #[test]
    fn test_init_tree_state_collapses_all_nodes_by_default() {
        let project = sample_project();
        let mut index = build_tui_index(&project);
        assert!(
            !index.node_paths.is_empty(),
            "index should have built non-trivial node paths for the test"
        );

        let state = init_tree_state(&mut index);

        assert!(
            state.opened().is_empty(),
            "no tree nodes should be expanded on initialization"
        );
        assert_eq!(
            state.selected(),
            &["root".to_string()],
            "root should remain selected on initialization"
        );
    }

    #[test]
    fn test_selected_node_context_returns_root_context() {
        let project = sample_project();
        let mut index = build_tui_index(&project);
        let state = init_tree_state(&mut index);

        let ctx = selected_node_context(&state, &index).expect("root should be selectable");
        assert_eq!(ctx.step_text, ".", "root label is the project dir name");
        assert_eq!(ctx.path_labels, &["."], "root path is just the root label");
        assert_eq!(ctx.location_count, 0, "root has no source locations");
    }

    #[test]
    fn captured_scenarios_mark_tree_labels() {
        let project = sample_project();
        let mut index = build_tui_index(&project);
        let _ = init_tree_state(&mut index);
        assert!(
            !format!("{:?}", index.items).contains('●'),
            "no marker without captures"
        );

        index.set_captured_scenarios(HashMap::from([((0usize, 0usize), 3usize)]));

        assert!(
            format!("{:?}", index.items).contains("●3"),
            "marker missing: {:?}",
            index.items
        );
        // Labels stay plain so filters and AI context never see the marker.
        assert!(index.node_labels.values().any(|label| label == "a"));
    }

    #[test]
    fn clearing_captures_removes_the_marker() {
        let project = sample_project();
        let mut index = build_tui_index(&project);
        let _ = init_tree_state(&mut index);
        index.set_captured_scenarios(HashMap::from([((0usize, 0usize), 1usize)]));
        assert!(format!("{:?}", index.items).contains("●1"));

        index.set_captured_scenarios(HashMap::new());

        assert!(!format!("{:?}", index.items).contains('●'));
    }

    #[test]
    fn test_node_style_matches_compute_node_categories() {
        use super::{HighlightCategory, Modifier, Style, theme};
        let project = sample_project();
        let mut index = build_tui_index(&project);
        let _ = init_tree_state(&mut index);

        let all_ids: Vec<String> = index.node_labels.keys().cloned().collect();
        for selected_id in &all_ids {
            let expected_cats = index.compute_node_categories(selected_id);
            index.apply_highlight_categories(selected_id);
            for id in &all_ids {
                let path = index.node_paths.get(id).expect("node path");
                let actual_style = index.node_style(id, path);
                let expected_style = match expected_cats.get(id) {
                    Some(HighlightCategory::Selected) => {
                        index.base_styles.get(id).copied().unwrap_or_default()
                    }
                    Some(HighlightCategory::Ancestor) => Style::default().fg(theme::PRIMARY),
                    Some(HighlightCategory::Descendant) => Style::default().fg(theme::SUCCESS),
                    Some(HighlightCategory::Sibling) | None => {
                        index.base_styles.get(id).copied().unwrap_or_default()
                    }
                    Some(HighlightCategory::GrayedOut) => Style::default()
                        .fg(theme::MUTED)
                        .add_modifier(Modifier::DIM),
                };
                assert_eq!(
                    actual_style, expected_style,
                    "style mismatch for {id} when {selected_id} is selected"
                );
            }
        }
    }
}
