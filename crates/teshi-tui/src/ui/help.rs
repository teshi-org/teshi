//! Modal User Guide & Shortcut Reference modeled on iCode's `GuideDialog`.
//!
//! Layout mirrors iCode's two-pane documentation reader:
//! - Outer modal card: 94% width (min 60, max 220), 90% height, dimmed backdrop.
//! - Top border: bold title on the left, clickable language switch on the right
//!   (`Space` cycles the document body language without changing app settings).
//! - Left pane (30% width, clamped 26..=38): clickable topic list with a solid
//!   vertical divider on its right edge.
//! - Right pane (remaining width): Markdown body rendered through
//!   [`crate::markdown::render_markdown_width`] with a draggable vertical
//!   scrollbar on the right edge.
//! - Bottom border: navigation hints on the left, clickable `Close [Esc]` on the
//!   right.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Clear, Paragraph};
use teshi_engine::EffectiveUiLocale;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, ClickableRegion, MainTab, VerticalScrollTarget};
use crate::keymap::Action;
use crate::theme;

use super::{dialog, overlay};

/// Number of guide topics in the left navigation tree.
pub const TOPIC_COUNT: usize = 8;

/// Transient state for the modal User Guide (`?` / `F1` / `:help` / `/help`).
#[derive(Debug, Clone)]
pub struct HelpGuideState {
    pub active: bool,
    pub selected_topic: usize,
    /// `false` when the left topic list owns `j`/`k`, `true` when the right
    /// Markdown reader owns `j`/`k`.
    pub focus_doc: bool,
    pub doc_scroll: usize,
    pub doc_max_scroll: usize,
    /// Document body language (cycled independently via `Space`).
    pub doc_locale: EffectiveUiLocale,
    pub tree_rect: Option<Rect>,
    pub doc_rect: Option<Rect>,
    /// Whether the Help `/` search input is actively editing.
    pub search_active: bool,
    /// Query buffer for `/` search across all Help topics.
    pub search_query: crate::authoring_tab::LineInput,
    /// Matched `(topic_index, rendered_row_index)` entries across all topics.
    pub search_matches: Vec<(usize, usize)>,
    /// Active match index inside `search_matches`.
    pub search_match_idx: Option<usize>,
}

impl Default for HelpGuideState {
    fn default() -> Self {
        Self {
            active: false,
            selected_topic: 0,
            focus_doc: false,
            doc_scroll: 0,
            doc_max_scroll: 0,
            doc_locale: EffectiveUiLocale::En,
            tree_rect: None,
            doc_rect: None,
            search_active: false,
            search_query: crate::authoring_tab::LineInput::default(),
            search_matches: Vec::new(),
            search_match_idx: None,
        }
    }
}

impl HelpGuideState {
    /// Opens the guide positioned on the topic matching `active_tab`.
    pub fn open_for_tab(&mut self, active_tab: MainTab) {
        self.active = true;
        self.selected_topic = match active_tab {
            MainTab::Requirements => 1,
            MainTab::TestPoints => 2,
            MainTab::Ai => 3,
            MainTab::Explore => 4,
            MainTab::MindMap => 5,
        };
        self.focus_doc = false;
        self.doc_scroll = 0;
        self.doc_locale = crate::i18n::effective_locale();
        self.clear_search();
    }

    pub fn close(&mut self) {
        self.active = false;
        self.clear_search();
    }

    pub fn clear_search(&mut self) {
        self.search_active = false;
        self.search_query.clear();
        self.search_matches.clear();
        self.search_match_idx = None;
    }

    pub fn select_topic(&mut self, index: usize) {
        let clamped = index.min(TOPIC_COUNT - 1);
        if self.selected_topic != clamped {
            self.selected_topic = clamped;
            self.doc_scroll = 0;
        }
    }

    /// Toggles the guide document body language without affecting global settings.
    pub fn cycle_language(&mut self) {
        self.doc_locale = match self.doc_locale {
            EffectiveUiLocale::En => EffectiveUiLocale::ZhCn,
            EffectiveUiLocale::ZhCn => EffectiveUiLocale::En,
        };
        if !self.search_query.text().trim().is_empty() {
            self.refresh_search(true);
        }
    }

    fn doc_wrap_width(&self) -> u16 {
        self.doc_rect
            .map_or(60, |r| r.width.saturating_sub(3).max(20))
    }

    /// Recomputes matches across all topics and optionally jumps to the first match.
    pub fn refresh_search(&mut self, jump: bool) {
        let needle = self.search_query.text().trim().to_lowercase();
        if needle.is_empty() {
            self.search_matches.clear();
            self.search_match_idx = None;
            return;
        }
        let width = self.doc_wrap_width();
        let mut matches = Vec::new();
        for topic in 0..TOPIC_COUNT {
            let md = topic_markdown(topic, self.doc_locale);
            let lines = crate::markdown::render_markdown_width(md, width);
            for (row, line) in lines.iter().enumerate() {
                let plain: String = line
                    .spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect();
                if plain.to_lowercase().contains(&needle) {
                    matches.push((topic, row));
                }
            }
        }
        self.search_matches = matches;
        if self.search_matches.is_empty() {
            self.search_match_idx = None;
            return;
        }
        let idx = if jump {
            self.search_matches
                .iter()
                .position(|&(t, _)| t == self.selected_topic)
                .unwrap_or(0)
        } else {
            self.search_match_idx
                .map_or(0, |i| i.min(self.search_matches.len() - 1))
        };
        self.search_match_idx = Some(idx);
        let (topic, row) = self.search_matches[idx];
        self.selected_topic = topic;
        self.doc_scroll = row.saturating_sub(2);
    }

    /// Jumps to the next/previous match across all Help topics.
    pub fn step_search(&mut self, delta: isize) {
        if self.search_query.text().trim().is_empty() {
            return;
        }
        if self.search_matches.is_empty() {
            self.refresh_search(true);
            return;
        }
        let len = self.search_matches.len();
        let next = match self.search_match_idx {
            Some(cur) => (cur as isize + delta).rem_euclid(len as isize) as usize,
            None => {
                if delta < 0 {
                    len - 1
                } else {
                    0
                }
            }
        };
        self.search_match_idx = Some(next);
        let (topic, row) = self.search_matches[next];
        self.selected_topic = topic;
        self.doc_scroll = row.saturating_sub(2);
    }

    fn topic_match_count(&self, topic: usize) -> usize {
        self.search_matches
            .iter()
            .filter(|&&(t, _)| t == topic)
            .count()
    }

    pub fn scroll_doc(&mut self, delta: isize) {
        if delta < 0 {
            self.doc_scroll = self.doc_scroll.saturating_sub(delta.unsigned_abs());
        } else {
            self.doc_scroll = self
                .doc_scroll
                .saturating_add(delta as usize)
                .min(self.doc_max_scroll);
        }
    }
}

/// Renders the two-pane User Guide modal when `app.help_guide.active` is true.
pub(super) fn render_help_guide(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if !app.help_guide.active {
        return;
    }
    const GUIDE_SPEC: overlay::OverlaySpec = overlay::OverlaySpec::viewer(94, 60, 220, 90, 12, 60);
    let panel = GUIDE_SPEC.rect(area, (0, 0));
    if panel.width < 24 || panel.height < 8 {
        return;
    }
    app.modal_card_rect = Some(panel);
    app.help_guide.tree_rect = None;
    app.help_guide.doc_rect = None;

    dialog::dim_backdrop(frame, area);
    frame.render_widget(Clear, panel);

    let ui_locale = crate::i18n::effective_locale();
    let title = match ui_locale {
        EffectiveUiLocale::ZhCn => " Teshi 用户指南 ",
        EffectiveUiLocale::En => " Teshi User Guide ",
    };
    let doc_lang_name = match app.help_guide.doc_locale {
        EffectiveUiLocale::ZhCn => "简体中文",
        EffectiveUiLocale::En => "English",
    };
    let full_lang_subtitle = match ui_locale {
        EffectiveUiLocale::ZhCn => format!(" 语言: {doc_lang_name} (按空格切换) "),
        EffectiveUiLocale::En => format!(" Language: {doc_lang_name} (Space to switch) "),
    };
    let compact_lang_subtitle = format!(" {doc_lang_name} ");
    let lang_subtitle = if (full_lang_subtitle.width() as u16) + 2 < panel.width {
        full_lang_subtitle
    } else {
        compact_lang_subtitle
    };
    let close_label = crate::i18n::t("settings.close_btn");

    let focus_hint = match ui_locale {
        EffectiveUiLocale::ZhCn => " Tab 切换窗格 · / 搜索 ",
        EffectiveUiLocale::En => " Tab switch pane · / search ",
    };
    let mut block = theme::dialog_block(
        Line::styled(
            title,
            Style::default()
                .fg(theme::PRIMARY)
                .add_modifier(Modifier::BOLD),
        ),
        false,
    )
    .border_style(Style::default().fg(theme::BORDER))
    .title_top(
        Line::styled(
            close_label,
            Style::default()
                .fg(theme::PRIMARY)
                .add_modifier(Modifier::BOLD),
        )
        .right_aligned(),
    )
    .title_bottom(
        Line::styled(lang_subtitle.clone(), Style::default().fg(theme::PRIMARY)).right_aligned(),
    );
    if (focus_hint.width() + lang_subtitle.width() + 4) <= usize::from(panel.width) {
        block = block.title_bottom(Line::styled(focus_hint, theme::muted()).left_aligned());
    }
    let inner = block.inner(panel);
    frame.render_widget(block, panel);

    // Register clickable top-right Close button so touch users can always dismiss Help.
    let close_w = close_label.width() as u16;
    if panel.width > close_w + 2 {
        app.clickable_regions.push(ClickableRegion::ActionButton {
            rect: Rect::new(
                panel.right().saturating_sub(close_w + 1),
                panel.y,
                close_w,
                1,
            ),
            action: Action::HelpPanelClose,
            modal: true,
        });
    }

    // Register clickable bottom-right Language subtitle (matches iCode's Space toggle).
    let lang_w = lang_subtitle.width() as u16;
    if panel.width > lang_w + 2 {
        app.clickable_regions.push(ClickableRegion::ActionButton {
            rect: Rect::new(
                panel.right().saturating_sub(lang_w + 1),
                panel.bottom().saturating_sub(1),
                lang_w,
                1,
            ),
            action: Action::HelpCycleLanguage,
            modal: true,
        });
    }

    if inner.width < 12 || inner.height < 3 {
        return;
    }

    let show_search = (app.help_guide.search_active
        || !app.help_guide.search_query.text().trim().is_empty())
        && inner.height >= 4;
    let inner = if show_search {
        let [search_row, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(inner);
        render_help_search_bar(frame, app, search_row);
        rest
    } else {
        inner
    };

    // On narrow phone widths (< 52 cols), stack topics above the doc body so
    // Markdown remains readable instead of being squeezed into 20 columns.
    if inner.width < 52 && inner.height >= 8 {
        let tree_h = (inner.height / 3).clamp(4, 7);
        let [tree_area, divider_area, doc_outer] = Layout::vertical([
            Constraint::Length(tree_h),
            Constraint::Length(1),
            Constraint::Min(3),
        ])
        .areas(inner);
        app.help_guide.tree_rect = Some(tree_area);
        app.help_guide.doc_rect = Some(doc_outer);
        render_topic_tree(frame, app, tree_area, ui_locale);
        frame.render_widget(
            Paragraph::new(Line::styled(
                "─".repeat(divider_area.width as usize),
                Style::default().fg(theme::BORDER).bg(theme::DIALOG_BG),
            )),
            divider_area,
        );
        render_topic_doc(frame, app, doc_outer);
        return;
    }

    // Two-pane split matching iCode's GuideDialog: left topic tree (30%,
    // clamped 28..=40 on wide terminals), 1-col divider, right Markdown body.
    let tree_w = if inner.width >= 64 {
        (inner.width * 3 / 10).clamp(28, 40)
    } else {
        (inner.width / 3).max(12)
    };
    let [tree_area, divider_area, doc_outer] = Layout::horizontal([
        Constraint::Length(tree_w),
        Constraint::Length(1),
        Constraint::Min(10),
    ])
    .areas(inner);

    app.help_guide.tree_rect = Some(tree_area);
    app.help_guide.doc_rect = Some(doc_outer);

    render_topic_tree(frame, app, tree_area, ui_locale);

    // Subtle vertical divider matching iCode's `#gd-tree { border-right: solid ... }`.
    let div_lines: Vec<Line<'static>> = (0..divider_area.height)
        .map(|_| Line::styled("│", Style::default().fg(theme::BORDER).bg(theme::DIALOG_BG)))
        .collect();
    frame.render_widget(Paragraph::new(div_lines), divider_area);

    render_topic_doc(frame, app, doc_outer);
}

struct GuideGroup {
    zh: &'static str,
    en: &'static str,
    topics: &'static [usize],
}

const GUIDE_GROUPS: &[GuideGroup] = &[
    GuideGroup {
        zh: "快速开始",
        en: "Quick Start",
        topics: &[0],
    },
    GuideGroup {
        zh: "工作区",
        en: "Workspaces",
        topics: &[1, 2, 3, 4, 5],
    },
    GuideGroup {
        zh: "参考",
        en: "Reference",
        topics: &[6, 7],
    },
];

fn render_help_search_bar(frame: &mut Frame<'_>, app: &App, rect: Rect) {
    let query = app.help_guide.search_query.text();
    let count = app.help_guide.search_matches.len();
    let count_text = if query.trim().is_empty() {
        String::new()
    } else if count == 0 {
        "  no match".to_string()
    } else {
        let cur = app
            .help_guide
            .search_match_idx
            .map_or(1, |i| i + 1)
            .min(count);
        format!("  {cur}/{count}")
    };
    let hint = if app.help_guide.search_active {
        "  Enter jump · Esc clear"
    } else {
        "  n/N next/prev · / edit · Esc clear"
    };
    let mut spans = vec![Span::styled(
        " /",
        Style::default()
            .fg(theme::PRIMARY)
            .bg(theme::FOOTER_BG)
            .add_modifier(Modifier::BOLD),
    )];
    if app.help_guide.search_active {
        let (before, after) = app.help_guide.search_query.split_at_cursor();
        spans.push(Span::styled(
            before.to_string(),
            Style::default().fg(theme::FG).bg(theme::FOOTER_BG),
        ));
        spans.push(Span::styled(
            "▏",
            Style::default().fg(theme::PRIMARY).bg(theme::FOOTER_BG),
        ));
        spans.push(Span::styled(
            after.to_string(),
            Style::default().fg(theme::FG).bg(theme::FOOTER_BG),
        ));
    } else {
        spans.push(Span::styled(
            query.to_string(),
            Style::default().fg(theme::FG).bg(theme::FOOTER_BG),
        ));
    }
    if !count_text.is_empty() {
        let color = if count == 0 {
            theme::ERROR
        } else {
            theme::SUCCESS
        };
        spans.push(Span::styled(
            count_text,
            Style::default()
                .fg(color)
                .bg(theme::FOOTER_BG)
                .add_modifier(Modifier::BOLD),
        ));
    }
    spans.push(Span::styled(hint, theme::muted().bg(theme::FOOTER_BG)));
    let line = super::pad_line_to_width(
        super::truncate_line_to_cols(Line::from(spans), rect.width),
        rect.width,
        Style::default().bg(theme::FOOTER_BG),
    );
    frame.render_widget(Paragraph::new(line), rect);
}

fn render_topic_tree(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    ui_locale: EffectiveUiLocale,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let focused = !app.help_guide.focus_doc;
    let mouse = app.mouse_position;
    let has_search = !app.help_guide.search_query.text().trim().is_empty();
    let mut all_rows: Vec<(Option<usize>, Line<'static>)> =
        Vec::with_capacity(TOPIC_COUNT + GUIDE_GROUPS.len());
    let mut selected_row_idx = 0usize;

    for group in GUIDE_GROUPS {
        let group_title = match ui_locale {
            EffectiveUiLocale::ZhCn => group.zh,
            EffectiveUiLocale::En => group.en,
        };
        all_rows.push((
            None,
            Line::from(vec![
                Span::raw(" "),
                Span::styled("▼", Style::default().fg(theme::FG)),
                Span::styled(
                    group_title.to_string(),
                    Style::default().fg(theme::FG).add_modifier(Modifier::BOLD),
                ),
            ]),
        ));

        for (pos, &topic_idx) in group.topics.iter().enumerate() {
            let is_last = pos + 1 == group.topics.len();
            let selected = topic_idx == app.help_guide.selected_topic;
            if selected {
                selected_row_idx = all_rows.len();
            }
            let branch = if is_last {
                " └── "
            } else {
                " ├── "
            };
            let label = topic_label(topic_idx, ui_locale);
            let match_count = if has_search {
                app.help_guide.topic_match_count(topic_idx)
            } else {
                0
            };
            let suffix = if match_count > 0 {
                format!(" ({match_count})")
            } else {
                String::new()
            };
            let label_style = if selected {
                if focused {
                    Style::default()
                        .fg(theme::CHIP_FG)
                        .bg(theme::PRIMARY)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(theme::FG)
                        .bg(theme::SELECTION_INACTIVE_BG)
                        .add_modifier(Modifier::BOLD)
                }
            } else if match_count > 0 {
                Style::default()
                    .fg(theme::SUCCESS)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::FG)
            };

            let mut spans = vec![
                Span::styled(branch, Style::default().fg(theme::BORDER)),
                Span::styled(label.to_string(), label_style),
            ];
            if !suffix.is_empty() {
                spans.push(Span::styled(
                    suffix,
                    if selected {
                        label_style
                    } else {
                        Style::default().fg(theme::WARNING)
                    },
                ));
            }
            all_rows.push((Some(topic_idx), Line::from(spans)));
        }
    }

    let total = all_rows.len();
    let visible = usize::from(area.height);
    let has_bar = total > visible && area.width > 3;
    let content_w = area.width.saturating_sub(u16::from(has_bar));
    let start = if total <= visible {
        0
    } else {
        selected_row_idx
            .saturating_sub(visible.saturating_sub(2))
            .min(total - visible)
    };

    let mut visible_lines = Vec::with_capacity(visible);
    for (rel, (topic_opt, mut line)) in all_rows.into_iter().skip(start).take(visible).enumerate() {
        let row_y = area.y + rel as u16;
        if let Some(topic_idx) = topic_opt {
            let row_rect = Rect::new(area.x, row_y, content_w, 1);
            let hovered = mouse
                .is_some_and(|(mx, my)| row_rect.contains(ratatui::layout::Position::new(mx, my)));
            if hovered && topic_idx != app.help_guide.selected_topic {
                for span in &mut line.spans {
                    span.style = span.style.bg(theme::HOVER_BG);
                }
            }
            app.clickable_regions.push(ClickableRegion::ActionButton {
                rect: row_rect,
                action: Action::HelpSelectTopic(topic_idx),
                modal: true,
            });
        }
        visible_lines.push(line);
    }

    let tree_rect = Rect::new(area.x, area.y, content_w, area.height);
    frame.render_widget(
        Paragraph::new(theme::popup_rows(visible_lines, content_w)),
        tree_rect,
    );
    if has_bar {
        let bar = Rect::new(area.x + content_w, area.y, 1, area.height);
        theme::paint_scrollbar(
            frame.buffer_mut(),
            bar,
            total,
            start,
            theme::ScrollAxis::Vertical,
            theme::ThumbState::Idle,
        );
    }
}

fn render_topic_doc(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if area.width < 4 || area.height == 0 {
        return;
    }
    // 2-cell left padding like iCode's `#gd-doc { padding: 0 0 0 2; }`.
    let pad_left = 2.min(area.width.saturating_sub(2));
    let body_outer = Rect::new(
        area.x + pad_left,
        area.y,
        area.width.saturating_sub(pad_left),
        area.height,
    );
    let md = topic_markdown(app.help_guide.selected_topic, app.help_guide.doc_locale);

    // Reserve 1 column on the right for the vertical scrollbar when needed.
    let preliminary =
        crate::markdown::render_markdown_width(md, body_outer.width.saturating_sub(1).max(1));
    let total_rows = preliminary.len();
    let has_vbar = total_rows > body_outer.height as usize && body_outer.width >= 3;
    let doc_area = if has_vbar {
        Rect {
            width: body_outer.width - 1,
            ..body_outer
        }
    } else {
        body_outer
    };
    let mut rendered = if has_vbar {
        preliminary
    } else {
        crate::markdown::render_markdown_width(md, doc_area.width)
    };
    // Center the leading H1 heading to match iCode's GuideDialog document header.
    if let Some(first) = rendered.first_mut() {
        *first = first.clone().centered();
    }
    let query = app.help_guide.search_query.text().trim();
    if !query.is_empty() {
        let active_row = app
            .help_guide
            .search_match_idx
            .and_then(|i| app.help_guide.search_matches.get(i).copied())
            .filter(|&(topic, _)| topic == app.help_guide.selected_topic)
            .map(|(_, row)| row);
        for (row, line) in rendered.iter_mut().enumerate() {
            let owned = std::mem::take(line);
            *line = super::highlight_line_matches(owned, query, active_row == Some(row));
        }
    }

    let max_scroll = rendered.len().saturating_sub(doc_area.height as usize);
    app.help_guide.doc_max_scroll = max_scroll;
    app.help_guide.doc_scroll = app.help_guide.doc_scroll.min(max_scroll);

    frame.render_widget(
        Paragraph::new(Text::from(rendered))
            .scroll((app.help_guide.doc_scroll.min(u16::MAX as usize) as u16, 0)),
        doc_area,
    );

    if has_vbar {
        let vbar = Rect::new(doc_area.right(), doc_area.y, 1, doc_area.height);
        super::render_vertical_scrollbar(
            frame,
            app,
            VerticalScrollTarget::HelpGuideDoc,
            vbar,
            total_rows,
            app.help_guide.doc_scroll,
        );
    }
}

fn topic_label(index: usize, locale: EffectiveUiLocale) -> &'static str {
    match (index, locale) {
        (0, EffectiveUiLocale::ZhCn) => "概览与模式",
        (0, EffectiveUiLocale::En) => "Overview & Modes",
        (1, EffectiveUiLocale::ZhCn) => "需求文档",
        (1, EffectiveUiLocale::En) => "Requirements",
        (2, EffectiveUiLocale::ZhCn) => "测试点",
        (2, EffectiveUiLocale::En) => "Test Points",
        (3, EffectiveUiLocale::ZhCn) => "灵犀 (AI)",
        (3, EffectiveUiLocale::En) => "AI Chat",
        (4, EffectiveUiLocale::ZhCn) => "探索 (Explore)",
        (4, EffectiveUiLocale::En) => "Explore",
        (5, EffectiveUiLocale::ZhCn) => "思维导图 (MindMap)",
        (5, EffectiveUiLocale::En) => "MindMap",
        (6, EffectiveUiLocale::ZhCn) => "Vim 与命令行",
        (6, EffectiveUiLocale::En) => "Vim & Commands",
        (7, EffectiveUiLocale::ZhCn) => "鼠标与 GUI 操作",
        (_, _) => "Mouse & GUI",
    }
}

fn topic_markdown(index: usize, locale: EffectiveUiLocale) -> &'static str {
    match (index, locale) {
        (0, EffectiveUiLocale::ZhCn) => {
            r#"# 概览与模式

Teshi 终端界面融合了 **GUI 直观点击** 与 **Vim 高效键位**。底部状态栏实时显示当前模式徽章与聚焦面板路径。

## 全局快捷键

| 快捷键 | 作用 |
|---|---|
| `1` – `5` | 直接切换到 需求 / 测试点 / 灵犀 / 探索 / 思维导图 |
| `gt` / `gT` | 顺序切换到下一个 / 上一个标签页 |
| `Ctrl+W` + `h/j/k/l` 或方向键 | 在当前页可见面板间切换焦点 |
| `Ctrl+U` / `Ctrl+D` | 向上 / 向下半页滚动（全标签页通用） |
| `Ctrl+B` / `Ctrl+F` 或 `PgUp/PgDn` | 向上 / 向下整页滚动 |
| `gg` / `G` 或 `Home` / `End` | 跳到列表或文档首项 / 末项 |
| `:` | 打开底部 Ex 命令行（支持 `Tab` 自动补全） |
| `?` 或 `F1` | 打开 / 关闭本使用指南 |
| `F10` 或 `Ctrl+Shift+P` | 打开应用设置（语言、AI 提示词开关） |
| `Alt+W` | 打开工作区面板并定位当前目录（任意标签页 / 输入中均可；活跃对话框仍优先） |
| `Ctrl+S` / `s` | 保存当前正在编辑的缓冲区 |
| `Ctrl+G` | 在需求/AI 页折叠左侧栏；在测试点/探索/思维导图页打开需求联动选择弹窗 |
| `Ctrl+Q` 或 `:q` | 退出界面（后台守护进程与运行中的 Agent 保持运行；使用 `teshi daemon stop` 停止后台） |

## 交互模式

- **NORMAL / 浏览**：按键执行导航与命令，所有操作按钮均可用鼠标点击。
- **INSERT / 输入**：全部可打印字符直接输入，`Esc` 返回普通模式。
- **SEARCH / 搜索**：按 `/` 或点击标题栏搜索词进入实时过滤，`Enter` / 点 `✓` 确认，`Esc` / 点 `✗` 清空。
"#
        }
        (0, EffectiveUiLocale::En) => {
            r#"# Overview & Modes

Teshi combines **intuitive GUI mouse controls** with **fast Vim navigation**. The bottom status bar always shows your active mode chip and focused pane breadcrumb.

## Global Shortcuts

| Key | Action |
|---|---|
| `1` – `5` | Jump directly to Requirements / Test Points / AI / Explore / MindMap |
| `gt` / `gT` | Cycle to next / previous tab |
| `Ctrl+W` + `h/j/k/l` or Arrows | Move focus across visible panes |
| `Ctrl+U` / `Ctrl+D` | Scroll half-page up / down across all tabs |
| `Ctrl+B` / `Ctrl+F` or `PgUp/PgDn` | Page up / down |
| `gg` / `G` or `Home` / `End` | Jump to top / bottom |
| `:` | Open Ex command line (supports `Tab` autocomplete) |
| `?` or `F1` | Open / close this User Guide |
| `F10` or `Ctrl+Shift+P` | Open App Settings |
| `Alt+W` | Open the Workspace overlay at the current directory from any tab or while typing (active modals keep ownership) |
| `Ctrl+S` / `s` | Save the active editable buffer |
| `Ctrl+G` | Toggle the left pane in Requirements/AI, or open the requirement-link picker in Test Points/Explore/MindMap |
| `Ctrl+Q` or `:q` | Exit UI (background daemon and running agents keep running; use `teshi daemon stop` to stop) |

## Modes

- **NORMAL / BROWSE**: Navigation and command mode; pane chip buttons are always clickable.
- **INSERT / INPUT**: Printable characters type text; `Esc` returns to Normal.
- **SEARCH**: Press `/` or click the pane search title; press `Enter` or click `✓` to keep filter, `Esc` or `✗` to clear.
"#
        }
        (4, EffectiveUiLocale::ZhCn) => {
            r#"# 探索 (Explore)

四栏联动浏览与执行 BDD Feature：左侧 **功能树**，右上 **场景列表**，右下分为 **步骤** 与 **运行详情 (Run Details)**。

首次选择失败场景会定位到匹配的失败步骤。按 `Enter` 查看失败断言，按 `Esc` 返回。窄屏可点击顶部栏切换面板。

## 浏览模式快捷键

| 快捷键 | 作用 |
|---|---|
| `j/k` 或 `↑/↓` | 上下选择功能、场景、步骤或运行详情项 |
| `h/l` 或 `←/→` | 展开/折叠目录，或在各栏之间移动焦点 |
| `/` | 搜索功能名称与路径（支持点 `✓` 确认 / `✗` 清除） |
| `r` | 运行文件或目录中符合筛选条件的场景，其他栏中只运行当前场景 |
| `R` / `x` | 仅重跑当前范围内的失败场景 / 停止运行 |
| `a` | 将场景和执行记录附到灵犀草稿，保留已有输入，不自动发送 |
| `d` | 收起 / 展开运行详情面板（按项目记忆；编辑态点击右上角芯片切换） |
| `Ctrl+G` | 打开 / 关闭需求联动选择弹窗 |
| `e` | 进入当前 Feature 源码编辑器（也可双击场景行） |
| `Enter` | 切换目录 / 运行详情主操作（全屏看图、查看接口、日志或指标） |
| `Space` / `Alt+1…7` | 展开或收起全部 HTTP 预览 / 单个分区 |
| `Tab` / `/` / `y` / `Esc` | 全屏查看时切换分区 / 搜索 / 复制分区 / 退出 |
| `Y` | 复制脱敏的 cURL 示例（POSIX shell） |
| `p` / `o` / `y` | 切换明文 / 系统外部打开 / 复制路径或 URL |
| `F6` | 手动重新扫描 Feature 文件 |

## 源码编辑模式

| 快捷键 | 作用 |
|---|---|
| `i` / `Enter` | 编辑当前步骤或标题；光标在关键字时打开关键字选择器 |
| `o` / `O` | 在下方 / 上方插入新步骤 |
| `dd` / `yy` / `p` | 删除 / 复制 / 粘贴步骤 |
| `Ctrl+J` / `Ctrl+K` | 向下 / 向上移动步骤块 |
| `Space` / `Ctrl+Space` | 折叠当前场景 / 全部场景 |
| `u` / `Ctrl+R` | 撤销 / 重做 |
| `F4` | 切换自由源码编辑，可修改标签、表格、DocString 和空场景 |
| `F5` / `Ctrl+S` / `Esc` | 后台运行 / 保存 / 返回浏览模式 |
"#
        }
        (4, EffectiveUiLocale::En) => {
            r#"# Explore

Four-pane BDD Feature browser and runner: **Features** on the left, **Scenarios** top-right, and **Steps** + **Run Details** bottom-right.

On a failed scenario, the first visit selects a matching failed step. Press `Enter` to inspect the failed assertion and `Esc` to return. On narrow screens, click the pane strip to switch views.

## Browse Mode

| Key | Action |
|---|---|
| `j/k` or `↑/↓` | Navigate features, scenarios, steps, or detail items |
| `h/l` or `←/→` | Expand/collapse directories or move focus across panes |
| `/` | Search features by title or path (click `✓` to commit, `✗` to clear) |
| `r` | Run matching scenarios in a file or directory, or the selected scenario in other panes |
| `R` / `x` | Rerun failures in scope / stop the run |
| `a` | Attach this scenario and run to an editable AI draft without submitting it |
| `d` | Collapse/expand Run Details (persisted per project; use header chip in editor) |
| `Ctrl+G` | Open or close the requirement-link picker modal |
| `e` | Open Feature source editor (or double-click a scenario) |
| `Enter` | Toggle directory / Run Details primary action (inspect HTTP, log, metric or screenshot, open file) |
| `Space` / `Alt+1…7` | Toggle all HTTP previews / one section |
| `Tab` / `/` / `y` / `Esc` | In fullscreen, switch sections / search / copy section / exit |
| `Y` | Copy a redacted cURL example (POSIX shell) |
| `p` / `o` / `y` | Toggle plaintext / open externally / copy path or URL |
| `F6` | Rescan Feature files |

## Feature Source Editor

| Key | Action |
|---|---|
| `i` / `Enter` | Edit selected step/title; opens keyword picker when focused on keyword |
| `o` / `O` | Insert step below / above |
| `dd` / `yy` / `p` | Delete / yank / paste step |
| `Ctrl+J` / `Ctrl+K` | Move step block down / up |
| `Space` / `Ctrl+Space` | Fold current scenario / fold all |
| `u` / `Ctrl+R` | Undo / redo |
| `F4` | Toggle free-form editing for tags, tables, DocStrings and empty scenarios |
| `F5` / `Ctrl+S` / `Esc` | Run in background / save / return to browse |
"#
        }
        (5, EffectiveUiLocale::ZhCn) => {
            r#"# 思维导图 (MindMap)

以公共步骤前缀树可视化当前项目或 Feature 的场景结构，右侧支持场景源码预览与内置 AI 对话面板。

## 常用快捷键

| 快捷键 | 作用 |
|---|---|
| `j/k` 或 `↑/↓` | 移动到上一个 / 下一个树节点 |
| `h/l` 或 `←/→` | 折叠 / 展开节点 |
| `Space` | 切换当前节点展开状态 |
| `J/K` 或 `Shift+↑/↓` | 跳转到上一个 / 下一个同级节点 |
| `[` / `]` | 切换当前节点的上一个 / 下一个关联场景位置 |
| `o` | 打开多场景位置切换列表（仅当步骤出现在多个场景中时有效） |
| `e` | 在探索（Explore）中直接打开当前预览的场景与步骤 |
| `p` | 显示 / 隐藏右侧场景预览与 AI 面板 |
| `Ctrl+G` | 打开 / 关闭需求联动选择弹窗 |
| `a` | 将选中步骤与场景预览附带为可编辑的 AI 草稿（不会自动发送） |
| `Enter` | 将焦点切换到右侧 AI 对话面板（窄屏下按需展开） |
"#
        }
        (5, EffectiveUiLocale::En) => {
            r#"# MindMap

Visualizes shared step prefixes as a collapsible trie, with a live scenario preview and embedded AI chat panel on the right.

## Shortcuts

| Key | Action |
|---|---|
| `j/k` or `↑/↓` | Next / previous tree node |
| `h/l` or `←/→` | Collapse / expand node |
| `Space` | Toggle node expansion |
| `J/K` or `Shift+↑/↓` | Previous / next sibling node |
| `[` / `]` | Previous / next associated scenario location |
| `o` | Open scenario location switcher (when the step appears in multiple scenarios) |
| `e` | Open the previewed scenario and step directly in Explore |
| `p` | Show / hide right preview & AI panel |
| `Ctrl+G` | Open or close the requirement-link picker modal |
| `a` | Attach the selected step and scenario preview as an editable AI draft (never auto-sent) |
| `Enter` | Focus the right AI chat panel (expands on demand at compact widths) |
"#
        }
        (3, EffectiveUiLocale::ZhCn) => {
            r#"# AI 对话

多会话 AI 助手工作台，支持原生模型与 ACP Agent、思考与工具过程折叠、排队追问及图片附件。

## 浏览模式 (NORMAL)

| 快捷键 | 作用 |
|---|---|
| `i` / `Enter` | 聚焦输入框开始输入 |
| `j/k` / `↑/↓` | 上下滚动对话记录 |
| `Ctrl+U` / `Ctrl+D` | 半页向上 / 向下滚动 |
| `h` / `Ctrl+W h` | 焦点移至左侧会话列表 |
| `h` / `←`、`l` / `→` | 在会话列表中切换层级（折叠项按 `l` 不会自动展开，直接滑向下一可见层级） |
| `j/k` / `↑/↓`、`Space` | 在会话列表中上下移动或切换展开状态。「还有 N 条」每次多显示 3 条，「收起」恢复为 3 条 |
| `Ctrl+G` | 折叠 / 展开左侧会话列表 |
| `[` / `]` | 切换上一个 / 下一个会话 |
| `n` / `Alt+N` | 优先跳转到最近新完成的会话。之后按已完成、待确认、草稿、运行中轮转。`Alt+N` 全局生效。 |
| `Alt+W` | 打开工作区面板并定位当前目录（全局生效） |
| `a` / `x` | 新建会话 / 关闭当前会话 |
| `s` | 收尾 / 恢复当前会话 |
| `z` | 展开 / 折叠「已收尾」分组 |
| `/` | 搜索全局会话（在会话列表聚焦时） |
| `m` | 打开模型配置面板 |

## 输入模式 (INPUT)

| 快捷键 | 作用 |
|---|---|
| `Enter` | 发送消息（AI 运行中时加入排队） |
| `Shift+Enter` / `Ctrl+J` | 插入换行 |
| `Ctrl+V` / `Alt+V` / 右键 | 粘贴文本或剪贴板截图（有选区时右键为复制） |
| `Ctrl+R` | 搜索当前会话历史提示词（`Tab` 可切换全部会话） |
| `Ctrl+O` | 打开草稿编辑器弹窗 |
| `Esc` | 返回浏览模式 |
| `Tab` / `Shift+Tab` | 在聊天记录、输入框与发送/中断按钮之间循环切换焦点 |

## ACP 权限提示

当 ACP Agent 请求权限时：

| 快捷键 | 作用 |
|---|---|
| `Enter` | 提交当前高亮选项（仅本次） |
| `w` | 记住允许（当前工作区或文件夹） |
| `Esc` | 拒绝 |
| `j/k` / 方向键 | 移动高亮 |

## 常用斜杠命令

`/help` `/new` `/resume` `/sessions` `/models` `/agent` `/settings` `/preferences` `/dir` `/workspace` `/generate` `/continue` `/fold` `/details` `/copy` `/paste`
"#
        }
        (3, EffectiveUiLocale::En) => {
            r#"# AI Chat

Multi-conversation AI workspace supporting Native models and ACP agents, collapsible thinking/tool blocks, follow-up queuing, and image attachments.

## Normal Mode

| Key | Action |
|---|---|
| `i` / `Enter` | Focus the composer input |
| `j/k` / `↑/↓` | Scroll transcript vertically |
| `Ctrl+U` / `Ctrl+D` | Half-page scroll up / down |
| `h` / `Ctrl+W h` | Move focus to the Chats sidebar |
| `h` / `←`, `l` / `→` | Navigate between levels in the Chats sidebar (`l` skips collapsed headers without auto-expanding) |
| `j/k` / `↑/↓`, `Space` | Move up/down or toggle the focused row in the Chats sidebar. `+N more` reveals 3 more and `Collapse` resets the group to 3 |
| `Ctrl+G` | Show / hide Chats sidebar |
| `[` / `]` | Previous / next conversation |
| `n` / `Alt+N` | Visit the newest completions first, then cycle through done, awaiting, drafts, and running conversations. `Alt+N` works globally. |
| `Alt+W` | Open the Workspace overlay at the current directory (works globally) |
| `a` / `x` | New conversation / close current |
| `s` | Settle / reopen conversation |
| `z` | Expand / collapse Settled shelf |
| `/` | Search global sessions (in Chats sidebar) |
| `m` | Open Model Profiles |

## Input Mode

| Key | Action |
|---|---|
| `Enter` | Send message (or queue while agent is running) |
| `Shift+Enter` / `Ctrl+J` | Insert newline |
| `Ctrl+V` / `Alt+V` / Right-click | Paste text or attach clipboard image (right-click copies when text is selected) |
| `Ctrl+R` | Search current chat prompt history (`Tab` toggles all chats) |
| `Ctrl+O` | Open draft editor modal |
| `Esc` | Return to Normal mode |
| `Tab` / `Shift+Tab` | Cycle focus across transcript, composer input, and Send/Stop button |

## ACP Permission Prompt

When an ACP agent asks for permission:

| Key | Action |
|---|---|
| `Enter` | Submit the highlighted option (this time only) |
| `w` | Remember allow for this workspace or folder |
| `Esc` | Reject |
| `j/k` / arrows | Move the highlight |

## Popular Slash Commands

`/help` `/new` `/resume` `/sessions` `/models` `/agent` `/settings` `/preferences` `/dir` `/workspace` `/generate` `/continue` `/fold` `/details` `/copy` `/paste`
"#
        }
        (1, EffectiveUiLocale::ZhCn) => {
            r#"# 需求文档 (Requirements)

三栏式需求管理与 Markdown 编辑：左侧 **目录树**、右上 **文档预览/源码**、右下 **关联测试点**。

## 目录树快捷键

| 快捷键 | 作用 |
|---|---|
| `j/k` / `↑/↓` | 上下选择目录或需求文档 |
| `h/l` / `←/→` | 折叠/展开目录；在文档行按 `l` 聚焦文档区 |
| `/` | 搜索需求标题、路径与 ID（支持点击 `✓` / `✗`） |
| `Space` | 打开当前行的操作菜单（目录、标签、筛选等） |
| `Ctrl+N` | 新建需求文档 |
| `i` / `o` / `g` / `H` | 迭代筛选 / 项目范围 / 视图切换 / 隐藏已完成 |
| `I` / `p` / `d` | 编辑迭代 / 编辑优先级 / 删除文档 |
| `Ctrl+G` | 折叠 / 展开左侧目录树 |

## 关联测试点

在文档预览或关联区按 `a` 添加测试点。请先按 `Ctrl+S` 保存需求草稿。
输入标题后按 `Enter` 保存。按 `Esc` 取消本次编辑。
在关联区按 `e` 编辑导图，`h/j/k/l` 移动，`i` 改名，`Space` 折叠或展开，`Esc` 返回预览。

## 预览与 Vim 源码编辑

| 快捷键 | 作用 |
|---|---|
| `e` / `i` | 从预览进入源码浏览（Browse）/ 直接插入（Insert） |
| `hjkl`、`w/b/e`、`0/^/$`、`gg/G` | Browse 模式光标移动 |
| `v` / `V` | 字符可视 / 行可视选中，按 `n` 从选中内容创建测试点 |
| `o/O`、`dd`、`yy`、`p/P`、`u`/`Ctrl+R` | 开行 / 删除 / 复制 / 粘贴 / 撤销重做 |
| `Ctrl+S` / `Esc` | 保存 / 逐级退回（Insert → Browse → Preview） |
"#
        }
        (1, EffectiveUiLocale::En) => {
            r#"# Requirements

Three-pane requirement library and Markdown editor: **Tree** on the left, **Preview / Source** top-right, and **Linked Test Points** bottom-right.

## Tree Shortcuts

| Key | Action |
|---|---|
| `j/k` / `↑/↓` | Navigate folders and documents |
| `h/l` / `←/→` | Collapse/expand folders; `l` on a document focuses the doc pane |
| `/` | Search titles, relative paths, and IDs (click `✓` / `✗` to confirm/clear) |
| `Space` | Open action menu (folders, tags, queries, membership) |
| `Ctrl+N` | New requirement document |
| `i` / `o` / `g` / `H` | Iteration filter / project scope / grouping view / toggle completed |
| `I` / `p` / `d` | Edit iteration / priority / delete document |
| `Ctrl+G` | Show / hide the left tree |

## Linked Test Points

Save the requirement with `Ctrl+S`. Press `a` in the document preview or linked pane to add a point.
Press `Enter` to save the title. `Esc` discards the edit. A blank title cancels the change.
In the linked pane, use `e` to edit the map, `h/j/k/l` to move, `i` to rename, `Space` to fold or expand and `Esc` to return.

## Preview & Vim Markdown Editor

| Key | Action |
|---|---|
| `e` / `i` | Enter Browse source view / start Insert at cursor |
| `hjkl`, `w/b/e`, `0/^/$`, `gg/G` | Cursor motion in Browse mode |
| `v` / `V` | Character / line visual selection; press `n` to create a test point |
| `o/O`, `dd`, `yy`, `p/P`, `u`/`Ctrl+R` | Open line / delete / yank / paste / undo & redo |
| `Ctrl+S` / `Esc` | Save / step back (`Insert → Browse → Preview`) |
"#
        }
        (2, EffectiveUiLocale::ZhCn) => {
            r#"# 测试点思维导图 (Test Points)

顶部栏的 **需求联动徽章**（点击或按 `Ctrl+G` / `b` 弹出需求选择弹窗，点击 `×` 取消联动）用于联动定位需求；左侧 **2D 思维导图画布** 呈现测试点层级、业务覆盖与实时运行状态（`○ 未覆盖` / `◐ 已关联` / `⠋ 运行中` / `✔ 通过` / `✖ 失败`）；右侧 **联动详情栏** 实时展示关联的 Gherkin 场景、需求来源、运行结果与精简备注。

## 常用快捷键

| 快捷键 | 作用 |
|---|---|
| `h/j/k/l` 或 `←↓↑→` | 画布内按空间位置在父/子/兄弟节点间导航；在右侧详情区移动字段/条目 |
| `Tab` / `Shift+Tab` / `Ctrl+W h/l` | 在 2D 导图画布、右侧字段与需求来源链接区之间切换焦点 |
| `b` / `Ctrl+G` | 打开 / 关闭需求联动选择弹窗（弹窗内支持 `/` 搜索、`Enter` 联动、`o` 跳转到需求、`x` 取消联动） |
| `Space` | 折叠 / 展开当前分支子树 |
| `/` | 搜索测试点，↑↓ 切换匹配项，Enter 定位，Esc 清除 |
| `PageUp` / `PageDown` | 滚动详情，`[` / `]` 切换关联场景 |
| `Enter` / `Esc` | 编辑时保存 / 取消 |
| `a` | 新增子测试点并原地编辑（输入含 `/` 时自动拆分为多级分支） |
| `n` / `O` | 新增同级测试点并原地编辑 |
| `i` / `e` / `Enter` | 原地编辑当前节点标题、分类分支名或右侧激活字段；在需求链接区跳转到需求 |
| `d` / `Delete` | 删除选中的测试点或整棵分类子树 |
| `u` / `Ctrl+R` | 撤销 / 重做（最多 50 步历史） |
| `g` | 为当前测试点或分支中未覆盖节点生成并关联带 `@teshi-tp:<id>` 的 Gherkin 场景 |
| `S` | 从项目内全部 `.feature` 文件反向提取未关联场景到思维导图 |
| `r` | 直接运行选中节点或其子树关联的所有 Scenario 并刷新状态 |
| `o` | 跳转到 Explore 视图对应 Gherkin 场景（也可点击检查器“打开场景”或双击场景行） |
| `f` | 循环切换状态筛选器（全部 / 未覆盖 / 已关联 / 通过 / 失败） |
| `z` / `0` | 切换全屏思维导图 / 将当前视图居中 |
| `s` / `Ctrl+S` | 保存 `testpoints/testpoints.json` |
| 拖拽 / 滚轮 / Shift+滚轮 | 上下与水平平移画布；单击选中节点，双击折叠分支或编辑叶子 |
"#
        }
        (2, EffectiveUiLocale::En) => {
            r#"# Test Points MindMap

The top-bar **Requirement link badge** (click or press `Ctrl+G` / `b` to open the picker modal, click `×` to unlink) links the active requirement; the **2D MindMap canvas** displays test-point hierarchy alongside live coverage & execution status (`○ Uncovered` / `◐ Linked` / `⠋ Running` / `✔ Passed` / `✖ Failed`), and the right **Linked Inspector** syncs associated Gherkin scenarios, requirement sources, run results, and concise notes.

## Shortcuts

| Key | Action |
|---|---|
| `h/j/k/l` or Arrows | Navigate spatially across canvas nodes (parent, child, siblings), or move Inspector items |
| `Tab` / `Shift+Tab` / `Ctrl+W h/l` | Cycle focus between Canvas, Inspector Fields, and Requirement Links |
| `b` / `Ctrl+G` | Open or close the requirement-link picker modal (supports `/` search, `Enter` to link, `o` to open Requirements, `x` to unlink) |
| `Space` | Collapse or expand the selected branch |
| `/` | Find a point, cycle matches with arrows, Enter selects, Esc clears |
| `PageUp` / `PageDown` | Scroll Inspector. Use `[` / `]` to select linked scenarios |
| `Enter` / `Esc` | Save / cancel an edit |
| `a` | Add child test point and edit inline (using `/` auto-splits nested branches) |
| `n` / `O` | Add sibling test point and edit inline |
| `i` / `e` / `Enter` | Edit node title or branch inline (or active Inspector field; follow link in Requirements) |
| `d` / `Delete` | Delete the selected test point or branch subtree |
| `u` / `Ctrl+R` | Undo / redo Test Points edits (up to 50 steps) |
| `g` | Scaffold and link `@teshi-tp:<id>` Scenarios for uncovered selected point(s) in matching `.feature` files |
| `S` | Reverse-extract unlinked `.feature` Scenarios across the project into the MindMap |
| `r` | Run all Scenarios linked to the selected node or subtree |
| `o` | Open linked Gherkin Scenario in Explore (or click Open in Inspector / double-click scenario row) |
| `f` | Cycle live status filter (All / Uncovered / Linked / Passed / Failed) |
| `z` / `0` | Toggle fullscreen MindMap canvas / center the viewport |
| `s` / `Ctrl+S` | Save `testpoints/testpoints.json` |
| Drag / Wheel / Shift+Wheel | Pan the 2D canvas vertically & horizontally; click selects, double-click folds branch or edits leaf |
"#
        }
        (6, EffectiveUiLocale::ZhCn) => {
            r#"# Vim 导航与 Ex 命令行

## 全标签页统一的 Vim 动作

| 快捷键 | 作用 |
|---|---|
| `hjkl` | 左 / 下 / 上 / 右导航 |
| `Ctrl+W` + `h/j/k/l` | 向相邻可见面板移动焦点 |
| `Ctrl+U` / `Ctrl+D` | 半页向上 / 向下滚动 |
| `Ctrl+B` / `Ctrl+F` | 整页向上 / 向下翻动 |
| `gg` / `G` | 跳到首项 / 末项 |
| `gt` / `gT` | 下一个 / 上一个标签页 |
| `?` / `F1` | 打开本帮助指南 |

## `:` Ex 命令行（支持 `Tab` 补全）

在任意普通模式下按 `:` 即可在底部输入命令，按 `Tab` 自动补全：

| 命令 | 作用 |
|---|---|
| `:q` / `:quit` | 安全退出 Teshi |
| `:w` / `:write` | 保存当前编辑器内容 |
| `:wq` / `:x` | 保存后退出 |
| `:h` / `:help` | 打开使用指南 |
| `:set` / `:settings` / `:pref` | 打开应用设置 |
| `:models` / `:sessions` / `:agent` | 打开模型 / 会话 / Agent 管理面板 |
| `:project` | 打开项目切换器 |
| `:workspace` / `:ws` | 打开工作区管理面板（或按名称切换） |
| `:1`–`:5` 或 `:req`/`:tp`/`:ai`/`:explore`/`:map` | 快速切换对应标签页 |

## 工作区管理面板

按 `Alt+W`、点击顶栏右上 `工作区` / `工作区：<名称>` 芯片、在项目切换器中按 `w`，或执行 `:workspace` / `/workspace` 打开：

| 视图 | 快捷键（所有操作均提供可点击按钮） |
|---|---|
| 列表 | `j/k` 选行，`Enter` 打开，`n` 新建，`i` 查看详情，`r` 重命名，`d` 注销，`Esc` 关闭 |
| 详情 | `Enter` 打开目录，`m` 添加目录，`a` 添加参考目录，`x` 移除目录或参考，`r` 重命名，`d` 注销，`Esc` 返回 |
| 表单 | `Tab` / `↑/↓` 切换字段，`Ctrl+U` 清空，`Ctrl+W` 删词，`Ctrl+A`/`Ctrl+E` 首尾，`Enter` 提交，`Esc` 取消 |
"#
        }
        (6, EffectiveUiLocale::En) => {
            r#"# Vim Navigation & Ex Command Line

## Unified Vim Motions Across All Tabs

| Key | Action |
|---|---|
| `hjkl` | Left / down / up / right navigation |
| `Ctrl+W` + `h/j/k/l` | Move focus to adjacent visible pane |
| `Ctrl+U` / `Ctrl+D` | Scroll half-page up / down |
| `Ctrl+B` / `Ctrl+F` | Scroll full-page up / down |
| `gg` / `G` | Jump to first / last item |
| `gt` / `gT` | Next / previous tab |
| `?` / `F1` | Open this User Guide |

## `:` Ex Command Line (with `Tab` Autocomplete)

Press `:` in any Normal/Browse mode to enter an Ex command, and press `Tab` to autocomplete:

| Command | Action |
|---|---|
| `:q` / `:quit` | Guarded quit |
| `:w` / `:write` | Save active buffer |
| `:wq` / `:x` | Save and quit |
| `:h` / `:help` | Open User Guide |
| `:set` / `:settings` / `:pref` | Open App Settings |
| `:models` / `:sessions` / `:agent` | Open Models / Sessions / Agent panel |
| `:project` | Open Project Picker |
| `:workspace` / `:ws` | Open Workspace overlay (or switch by name) |
| `:1`–`:5` or `:req`/`:tp`/`:ai`/`:explore`/`:map` | Switch active tab |

## Workspace Overlay

Open from any tab with `Alt+W`, by clicking the top-bar `Workspaces` / `Workspace: <name>` chip, pressing `w` in Project Picker, or running `:workspace` / `/workspace`:

| View | Keys (all actions also have clickable buttons) |
|---|---|
| Browse | `j/k` move, `Enter` open, `n` new, `i` inspect, `r` rename, `d` delete, `Esc` close |
| Detail | `Enter` open directory, `m` attach directory, `a` add ref, `x` remove directory/ref, `r` rename, `d` delete, `Esc` back |
| Forms | `Tab` / `↑/↓` switch fields, `Ctrl+U` clear, `Ctrl+W` delete word, `Ctrl+A`/`Ctrl+E` home/end, `Enter` save, `Esc` cancel |
"#
        }
        (7, EffectiveUiLocale::ZhCn) => {
            r#"# 鼠标与 GUI 操作

Teshi 所有核心工作流均可完全通过鼠标完成，悬停任意可交互控件时会自动提亮反馈。

## 点击与双击

- **顶栏标签与工作区芯片**：点击标签切换视图；点击右上 `工作区` / `工作区：<名称>` 芯片（或按 `Alt+W`）管理与切换工作区。
- **输入框目录选取**：AI 输入框下方工具栏右侧展示当前对话目录，点击可轻量选择工作区目录或任意本地目录（不影响已有聊天记录）。
- **目录树**：在 Explore 和 Requirements 中，**单击目录即可展开/折叠**。
- **双击快捷操作**：
  - 双击 Explore 场景行 → 进入源码编辑
  - 双击 Run Details 项 → 全屏查看截图 / 展开接口体 / 打开文件
  - 双击 MindMap 预览区 → 打开场景位置下拉框
  - 双击 Test Points 画布节点 → 折叠/展开分支或原地编辑叶子；双击需求链接或关联场景 → 直接跳转对应需求或 Gherkin
  - 双击弹窗列表项（会话 / 模型 / Agent / 关键字 / 变更摘要）→ 直接加载或应用
- **输入框光标定位**：点击 AI 输入框、Test Points 字段或模型表单字段，可将光标精准放到点击位置；再次点击或双击 Test Points 字段直接进入编辑。
- **标题栏搜索**：点击标题栏即可开始搜索，右侧提供绿色 **`✓`** 确认与橙色 **`✗`** 清空按钮。

## 滚动条与弹窗

- **全页面纵向滚动条**：滚轮按鼠标所在面板独立滚动；可直接拖拽任意面板右侧滑块，或点击轨道翻页。
- **弹窗遮罩关闭**：点击设置、选择器、帮助指南等非破坏性弹窗外部的暗色背景即可关闭。
"#
        }
        (_, _) => {
            r#"# Mouse & GUI Controls

Every major Teshi workflow works smoothly with the mouse, with live hover tinting on all interactive controls.

## Click & Double-Click

- **Top bar**: Click tabs to switch views; click the right-hand `Workspaces` / `Workspace: <name>` chip (or press `Alt+W`) to manage and switch workspaces.
- **Composer directory picker**: The right side of the AI composer toolbar (below the input) shows the active directory; click it to pick a workspace directory or any local folder without losing chat history.
- **Folder trees**: Single-clicking a folder in both Explore and Requirements toggles expand/collapse immediately.
- **Double-click actions**:
  - Double-click an Explore scenario → open Feature source editor
  - Double-click a Run Details item → fullscreen screenshot / expand exchange / open artifact
  - Double-click the MindMap preview → open scenario location dropdown
  - Double-click a Test Points canvas node → fold/expand branch or edit leaf inline; double-click a link or scenario → jump directly to Requirements or Gherkin
  - Double-click modal list rows (Sessions / Models / Agents / Keywords / Change Summary) → load or apply
- **Direct input carets**: Click inside AI Chat input, Test Points fields, or Model form fields to place the caret at the clicked character; click a selected Test Points field again (or double-click) to start typing.
- **Title-bar search**: Click the search title to start typing, then use the green **`✓`** button to confirm or amber **`✗`** button to clear.

## Scrollbars & Modals

- **Scrollbars everywhere**: Mouse wheel targets the pane under the pointer; drag any vertical or horizontal scrollbar thumb or click its track to page.
- **Backdrop dismiss**: Click the dimmed backdrop outside any non-destructive picker, settings card, or this User Guide to close it.
"#
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn help_search_jumps_across_topics_and_narrow_tree_scrolls_with_bar() {
        let mut app = App::from_args().expect("app init");
        app.help_guide.open_for_tab(MainTab::Explore);
        app.help_guide.doc_locale = EffectiveUiLocale::En;
        app.help_guide.search_query = crate::authoring_tab::LineInput::new("scrollbar");
        app.help_guide.refresh_search(true);
        assert!(
            !app.help_guide.search_matches.is_empty(),
            "search should find matches across topics"
        );
        let first_idx = app.help_guide.search_match_idx;
        if app.help_guide.search_matches.len() > 1 {
            app.help_guide.step_search(1);
            assert_ne!(app.help_guide.search_match_idx, first_idx);
        }

        // Narrow stacked layout scrolls the topic tree to keep topic 7 visible.
        app.help_guide.clear_search();
        app.help_guide.select_topic(TOPIC_COUNT - 1);
        let mut terminal = Terminal::new(TestBackend::new(46, 18)).unwrap();
        terminal
            .draw(|frame| render_help_guide(frame, &mut app, frame.area()))
            .unwrap();
        let tree_rect = app.help_guide.tree_rect.expect("tree rect rendered");
        let buf = terminal.backend().buffer();
        let tree_text: String = (tree_rect.y..tree_rect.bottom())
            .flat_map(|y| (tree_rect.x..tree_rect.right()).map(move |x| buf[(x, y)].symbol()))
            .collect();
        assert!(
            tree_text.contains("Mouse") || tree_text.contains("鼠标"),
            "selected last topic must scroll into view on narrow screen: {tree_text}"
        );
    }
}
