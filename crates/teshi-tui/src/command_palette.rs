//! Global fuzzy Command Palette modal (`F2` / `Alt+P` / `:palette`).

use crate::app::{App, ClickableRegion, MainTab};
use crate::authoring_tab::{CursorMotion, LineInput};
use crate::keymap::Action;
use crate::theme;
use crate::ui::dialog::dim_backdrop;
use crate::ui::overlay::OverlaySpec;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

/// Identifier for a built-in global palette command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaletteCommandId {
    TabRequirements,
    TabTestPoints,
    TabAi,
    TabExplore,
    TabMindMap,
    Save,
    OpenWorkspaces,
    SwitchProject,
    PickDirectory,
    ToggleWorkspaceLock,
    NewAiChat,
    OpenSessions,
    OpenModels,
    OpenAcpAgents,
    ToggleLeftPane,
    RunScenarios,
    RerunFailed,
    StopRun,
    CopyFailureReport,
    RefreshFeatures,
    NewRequirement,
    CycleTheme,
    OpenSettings,
    OpenHelp,
    Quit,
}

/// Static descriptor for one searchable Command Palette item.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PaletteEntry {
    pub id: PaletteCommandId,
    pub category: &'static str,
    pub title: &'static str,
    pub shortcut: &'static str,
    pub keywords: &'static str,
}

pub(crate) const PALETTE_ENTRIES: &[PaletteEntry] = &[
    PaletteEntry {
        id: PaletteCommandId::TabRequirements,
        category: "Navigate",
        title: "Switch to Requirements",
        shortcut: "1",
        keywords: "req issues docs markdown 需求",
    },
    PaletteEntry {
        id: PaletteCommandId::TabTestPoints,
        category: "Navigate",
        title: "Switch to Test Points",
        shortcut: "2",
        keywords: "tp mindmap canvas 测试点",
    },
    PaletteEntry {
        id: PaletteCommandId::TabAi,
        category: "Navigate",
        title: "Switch to AI Chat",
        shortcut: "3",
        keywords: "chat agent assistant 对话",
    },
    PaletteEntry {
        id: PaletteCommandId::TabExplore,
        category: "Navigate",
        title: "Switch to Explore",
        shortcut: "4",
        keywords: "features scenarios gherkin run 探索 测试",
    },
    PaletteEntry {
        id: PaletteCommandId::TabMindMap,
        category: "Navigate",
        title: "Switch to MindMap",
        shortcut: "5",
        keywords: "map tree steps 导图",
    },
    PaletteEntry {
        id: PaletteCommandId::Save,
        category: "Edit",
        title: "Save active buffer",
        shortcut: "Ctrl+S",
        keywords: "write file :w 保存",
    },
    PaletteEntry {
        id: PaletteCommandId::OpenWorkspaces,
        category: "Workspace",
        title: "Open Workspaces panel",
        shortcut: "Alt+W",
        keywords: "ws registry members 工作区",
    },
    PaletteEntry {
        id: PaletteCommandId::SwitchProject,
        category: "Workspace",
        title: "Switch or open project",
        shortcut: ":project",
        keywords: "folder repo open 项目",
    },
    PaletteEntry {
        id: PaletteCommandId::PickDirectory,
        category: "Workspace",
        title: "Pick chat working directory",
        shortcut: ":dir",
        keywords: "cwd folder 目录",
    },
    PaletteEntry {
        id: PaletteCommandId::ToggleWorkspaceLock,
        category: "Workspace",
        title: "Toggle workspace directory lock",
        shortcut: "Alt+L",
        keywords: "lock unlock pin 锁定",
    },
    PaletteEntry {
        id: PaletteCommandId::NewAiChat,
        category: "AI",
        title: "Start new AI conversation",
        shortcut: "/new",
        keywords: "session chat thread 新建会话",
    },
    PaletteEntry {
        id: PaletteCommandId::OpenSessions,
        category: "AI",
        title: "Browse saved AI sessions",
        shortcut: "/sessions",
        keywords: "history resume 会话列表",
    },
    PaletteEntry {
        id: PaletteCommandId::OpenModels,
        category: "AI",
        title: "Open Model settings",
        shortcut: "m",
        keywords: "llm provider api 模型",
    },
    PaletteEntry {
        id: PaletteCommandId::OpenAcpAgents,
        category: "AI",
        title: "Select or manage ACP Agents",
        shortcut: "/agent",
        keywords: "acp claude codex gemini 代理",
    },
    PaletteEntry {
        id: PaletteCommandId::ToggleLeftPane,
        category: "View",
        title: "Toggle sidebar / tree pane",
        shortcut: "Ctrl+G",
        keywords: "sidebar collapse expand 侧边栏",
    },
    PaletteEntry {
        id: PaletteCommandId::RunScenarios,
        category: "Explore",
        title: "Run selected scenarios",
        shortcut: "r",
        keywords: "execute test runner 运行测试",
    },
    PaletteEntry {
        id: PaletteCommandId::RerunFailed,
        category: "Explore",
        title: "Rerun failed scenarios",
        shortcut: "R",
        keywords: "retry failures 重跑失败",
    },
    PaletteEntry {
        id: PaletteCommandId::StopRun,
        category: "Explore",
        title: "Stop active test run",
        shortcut: "x",
        keywords: "cancel abort 停止运行",
    },
    PaletteEntry {
        id: PaletteCommandId::CopyFailureReport,
        category: "Explore",
        title: "Copy Markdown run/failure report",
        shortcut: "C",
        keywords: "clipboard summary 复制报告",
    },
    PaletteEntry {
        id: PaletteCommandId::RefreshFeatures,
        category: "Explore",
        title: "Refresh Feature files from disk",
        shortcut: "F5",
        keywords: "reload rescan 刷新",
    },
    PaletteEntry {
        id: PaletteCommandId::NewRequirement,
        category: "Authoring",
        title: "New Requirement document",
        shortcut: "Ctrl+N",
        keywords: "create issue spec 新建需求",
    },
    PaletteEntry {
        id: PaletteCommandId::CycleTheme,
        category: "Appearance",
        title: "Cycle color theme (Dark / Light / High Contrast / ANSI / No Color)",
        shortcut: ":theme",
        keywords: "theme dark light color no_color contrast 主题 浅色 深色",
    },
    PaletteEntry {
        id: PaletteCommandId::OpenSettings,
        category: "App",
        title: "Open App Settings",
        shortcut: "F10",
        keywords: "preferences config locale 设置",
    },
    PaletteEntry {
        id: PaletteCommandId::OpenHelp,
        category: "App",
        title: "Open User Guide & Shortcuts",
        shortcut: "F1",
        keywords: "help docs keybindings 帮助 快捷键",
    },
    PaletteEntry {
        id: PaletteCommandId::Quit,
        category: "App",
        title: "Quit Teshi",
        shortcut: "Ctrl+Q",
        keywords: "exit close :q 退出",
    },
];

/// Modal state for the global fuzzy Command Palette.
#[derive(Debug, Clone, Default)]
pub(crate) struct CommandPaletteState {
    pub active: bool,
    pub query: LineInput,
    pub selection: usize,
    pub panel_rect: Option<Rect>,
}

impl CommandPaletteState {
    pub fn open(&mut self) {
        self.active = true;
        self.query.clear();
        self.selection = 0;
    }

    pub fn close(&mut self) {
        self.active = false;
        self.query.clear();
        self.selection = 0;
        self.panel_rect = None;
    }

    /// Returns matching entries sorted by descending fuzzy match score.
    pub fn filtered_entries(&self) -> Vec<&'static PaletteEntry> {
        let query = self.query.text().trim();
        if query.is_empty() {
            return PALETTE_ENTRIES.iter().collect();
        }
        let mut scored: Vec<(i32, usize, &'static PaletteEntry)> = PALETTE_ENTRIES
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                let haystack = format!(
                    "{} {} {} {}",
                    entry.category, entry.title, entry.shortcut, entry.keywords
                );
                let title_score = fuzzy_score(query, entry.title).map(|s| s + 40);
                let full_score = fuzzy_score(query, &haystack);
                title_score
                    .into_iter()
                    .chain(full_score)
                    .max()
                    .map(|score| (score, idx, entry))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, _, entry)| entry).collect()
    }
}

/// Case-insensitive fuzzy scorer preferring prefix/substring matches over loose subsequences.
pub(crate) fn fuzzy_score(query: &str, haystack: &str) -> Option<i32> {
    let needle: Vec<char> = query.trim().to_lowercase().chars().collect();
    if needle.is_empty() {
        return Some(0);
    }
    let hay: Vec<char> = haystack.to_lowercase().chars().collect();
    let needle_str: String = needle.iter().collect();
    let hay_str: String = hay.iter().collect();
    if hay_str.starts_with(&needle_str) {
        return Some(200 - (hay.len() as i32).min(60));
    }
    if let Some(pos) = hay_str.find(&needle_str) {
        let boundary_bonus = if pos == 0 || hay_str.as_bytes()[pos - 1].is_ascii_whitespace() {
            30
        } else {
            0
        };
        return Some(120 + boundary_bonus - (pos as i32).min(60));
    }
    // Multi-word AND / subsequence match.
    let mut score = 40i32;
    let mut prev_match: Option<usize> = None;
    let mut hi = 0usize;
    for &nc in &needle {
        if nc.is_whitespace() {
            continue;
        }
        let mut found = None;
        while hi < hay.len() {
            if hay[hi] == nc {
                found = Some(hi);
                hi += 1;
                break;
            }
            hi += 1;
        }
        let pos = found?;
        if let Some(prev) = prev_match {
            if pos == prev + 1 {
                score += 8;
            } else {
                score -= ((pos - prev) as i32).min(6);
            }
        }
        if pos == 0 || !hay[pos - 1].is_alphanumeric() {
            score += 6;
        }
        prev_match = Some(pos);
    }
    Some(score)
}

impl App {
    pub(crate) fn open_command_palette(&mut self) {
        self.command_palette.open();
        self.quit_pending_confirm = false;
    }

    pub(crate) fn close_command_palette(&mut self) {
        self.command_palette.close();
    }

    pub(crate) fn execute_palette_entry(&mut self, id: PaletteCommandId) -> anyhow::Result<()> {
        self.command_palette.close();
        match id {
            PaletteCommandId::TabRequirements => self.select_tab(MainTab::Requirements),
            PaletteCommandId::TabTestPoints => self.select_tab(MainTab::TestPoints),
            PaletteCommandId::TabAi => self.select_tab(MainTab::Ai),
            PaletteCommandId::TabExplore => self.select_tab(MainTab::Explore),
            PaletteCommandId::TabMindMap => self.select_tab(MainTab::MindMap),
            PaletteCommandId::Save => {
                self.save_with_feedback();
            }
            PaletteCommandId::OpenWorkspaces => self.handle_action(Action::WorkspacePanelLocate)?,
            PaletteCommandId::SwitchProject => self.cmd_project(None)?,
            PaletteCommandId::PickDirectory => self.cmd_dir(None)?,
            PaletteCommandId::ToggleWorkspaceLock => {
                self.handle_action(Action::WorkspaceToggleLock)?
            }
            PaletteCommandId::NewAiChat => {
                self.select_tab(MainTab::Ai);
                self.handle_action(Action::AgentNew)?;
            }
            PaletteCommandId::OpenSessions => self.handle_action(Action::SessionPanelOpen)?,
            PaletteCommandId::OpenModels => self.handle_action(Action::ModelPanelOpen)?,
            PaletteCommandId::OpenAcpAgents => self.handle_action(Action::AiOpenAgentSelector)?,
            PaletteCommandId::ToggleLeftPane => self.handle_action(Action::ToggleLeftPane)?,
            PaletteCommandId::RunScenarios => {
                self.select_tab(MainTab::Explore);
                self.handle_action(Action::RunScenario)?;
            }
            PaletteCommandId::RerunFailed => {
                self.select_tab(MainTab::Explore);
                self.handle_action(Action::RerunFailed)?;
            }
            PaletteCommandId::StopRun => self.handle_action(Action::StopRun)?,
            PaletteCommandId::CopyFailureReport => {
                self.select_tab(MainTab::Explore);
                self.handle_action(Action::ExploreCopyFailureReport)?;
            }
            PaletteCommandId::RefreshFeatures => self.handle_action(Action::RefreshFeatures)?,
            PaletteCommandId::NewRequirement => {
                self.select_tab(MainTab::Requirements);
                self.handle_action(Action::ReqNewDocument)?;
            }
            PaletteCommandId::CycleTheme => self.cycle_ui_theme(),
            PaletteCommandId::OpenSettings => self.open_settings_panel(),
            PaletteCommandId::OpenHelp => self.open_help_guide(),
            PaletteCommandId::Quit => self.quit(),
        }
        Ok(())
    }

    /// Handles `F2` / `Alt+P` to toggle the global Command Palette, and owns
    /// keyboard input while the palette modal is open.
    pub(crate) fn handle_command_palette_key(&mut self, key: KeyEvent) -> anyhow::Result<bool> {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return Ok(false);
        }
        let is_toggle = (key.code == KeyCode::F(2) && key.modifiers.is_empty())
            || (matches!(key.code, KeyCode::Char('p' | 'P')) && key.modifiers == KeyModifiers::ALT);
        if !self.command_palette.active {
            if is_toggle && !self.prompt_owns_input() && !self.settings_panel_active {
                self.open_command_palette();
                return Ok(true);
            }
            return Ok(false);
        }
        if is_toggle || key.code == KeyCode::Esc {
            self.close_command_palette();
            return Ok(true);
        }
        if key.code == KeyCode::Char('q') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Ok(false);
        }
        let filtered = self.command_palette.filtered_entries();
        let count = filtered.len();
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('p') => {
                    if count > 0 {
                        self.command_palette.selection =
                            self.command_palette.selection.saturating_sub(1);
                    }
                    return Ok(true);
                }
                KeyCode::Char('n') => {
                    if count > 0 {
                        self.command_palette.selection =
                            (self.command_palette.selection + 1).min(count - 1);
                    }
                    return Ok(true);
                }
                KeyCode::Char('u') => {
                    self.command_palette.query.clear();
                    self.command_palette.selection = 0;
                    return Ok(true);
                }
                KeyCode::Char('c') => {
                    self.close_command_palette();
                    return Ok(true);
                }
                _ => return Ok(true),
            }
        }
        match key.code {
            KeyCode::Up => {
                if count > 0 {
                    self.command_palette.selection =
                        self.command_palette.selection.saturating_sub(1);
                }
            }
            KeyCode::Down => {
                if count > 0 {
                    self.command_palette.selection =
                        (self.command_palette.selection + 1).min(count - 1);
                }
            }
            KeyCode::PageUp => {
                self.command_palette.selection = self.command_palette.selection.saturating_sub(6);
            }
            KeyCode::PageDown => {
                if count > 0 {
                    self.command_palette.selection =
                        (self.command_palette.selection + 6).min(count - 1);
                }
            }
            KeyCode::Home => self.command_palette.query.move_cursor(CursorMotion::Home),
            KeyCode::End => self.command_palette.query.move_cursor(CursorMotion::End),
            KeyCode::Left => self.command_palette.query.move_cursor(CursorMotion::Left),
            KeyCode::Right => self.command_palette.query.move_cursor(CursorMotion::Right),
            KeyCode::Backspace => {
                self.command_palette.query.backspace();
                self.command_palette.selection = 0;
            }
            KeyCode::Delete => {
                self.command_palette.query.delete();
                self.command_palette.selection = 0;
            }
            KeyCode::Enter => {
                if let Some(entry) = filtered.get(self.command_palette.selection) {
                    self.execute_palette_entry(entry.id)?;
                }
            }
            KeyCode::Char(ch)
                if !ch.is_control()
                    && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT) =>
            {
                self.command_palette.query.insert(ch);
                self.command_palette.selection = 0;
            }
            _ => {}
        }
        Ok(true)
    }
}

/// Renders the centered Command Palette overlay.
pub(crate) fn render(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if !app.command_palette.active {
        return;
    }
    const PALETTE_SPEC: OverlaySpec = OverlaySpec::viewer(64, 44, 84, 72, 12, 22);
    let panel = PALETTE_SPEC.rect(area, (0, 0));
    if panel.width < 20 || panel.height < 7 {
        return;
    }
    app.modal_card_rect = Some(panel);
    app.command_palette.panel_rect = Some(panel);
    dim_backdrop(frame, area);
    frame.render_widget(Clear, panel);

    let filtered = app.command_palette.filtered_entries();
    let total = filtered.len();
    if total == 0 {
        app.command_palette.selection = 0;
    } else if app.command_palette.selection >= total {
        app.command_palette.selection = total - 1;
    }
    let selected = app.command_palette.selection;
    let count_title = if total == 0 {
        " Command Palette (0) ".to_string()
    } else {
        format!(" Command Palette ({}/{total}) ", selected + 1)
    };
    let block = theme::dialog_block(count_title, false)
        .border_style(Style::default().fg(theme::PRIMARY))
        .title_bottom(
            Line::styled(" Enter run · ↑/↓ move · Esc close ", theme::muted()).left_aligned(),
        );
    let inner = block.inner(panel);
    frame.render_widget(block, panel);
    if inner.width < 6 || inner.height < 3 {
        return;
    }

    let [input_row, sep_row, list_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .areas(inner);

    let (before, after) = app.command_palette.query.split_at_cursor();
    let mut input_spans = vec![
        Span::styled(
            " ⌘ ",
            Style::default()
                .fg(theme::PRIMARY)
                .bg(theme::FOOTER_BG)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            before.to_string(),
            Style::default().fg(theme::FG).bg(theme::FOOTER_BG),
        ),
        Span::styled(
            "▏",
            Style::default().fg(theme::PRIMARY).bg(theme::FOOTER_BG),
        ),
        Span::styled(
            after.to_string(),
            Style::default().fg(theme::FG).bg(theme::FOOTER_BG),
        ),
    ];
    if app.command_palette.query.text().is_empty() {
        input_spans.push(Span::styled(
            "Type to filter commands…",
            theme::muted().bg(theme::FOOTER_BG),
        ));
    }
    let input_line = Line::from(input_spans);
    frame.render_widget(
        Paragraph::new(input_line).style(Style::default().bg(theme::FOOTER_BG)),
        input_row,
    );
    frame.render_widget(
        Paragraph::new(Line::styled(
            "─".repeat(sep_row.width as usize),
            Style::default().fg(theme::BORDER).bg(theme::DIALOG_BG),
        )),
        sep_row,
    );

    if total == 0 {
        frame.render_widget(
            Paragraph::new(Line::styled(" No matching commands", theme::muted())),
            list_area,
        );
        return;
    }

    let visible = usize::from(list_area.height);
    let start = selected.saturating_sub(visible.saturating_sub(1));
    let has_bar = total > visible && list_area.width > 3;
    let row_w = list_area.width.saturating_sub(u16::from(has_bar));
    let mouse = app.mouse_position;

    for (rel, (idx, entry)) in filtered
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let y = list_area.y + rel as u16;
        let rect = Rect::new(list_area.x, y, row_w, 1);
        let is_selected = idx == selected;
        let hovered =
            mouse.is_some_and(|(mx, my)| rect.contains(ratatui::layout::Position::new(mx, my)));
        let base_bg = if is_selected {
            theme::TAB_ACTIVE_BG
        } else if hovered {
            theme::HOVER_BG
        } else {
            theme::DIALOG_BG
        };
        let cat = format!("[{}]", entry.category);
        let shortcut = entry.shortcut;
        let shortcut_w = shortcut.width() + 2;
        let prefix_w = 2 + cat.width() + 1;
        let title_budget = (row_w as usize).saturating_sub(prefix_w + shortcut_w);
        let title = crate::ui::truncate_ellipsis(entry.title, title_budget);
        let used = prefix_w + title.width();
        let gap = (row_w as usize).saturating_sub(used + shortcut_w);
        let title_style = if is_selected {
            Style::default()
                .fg(theme::PRIMARY)
                .bg(base_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme::FG).bg(base_bg)
        };
        let line = Line::from(vec![
            Span::styled(
                if is_selected { "▸ " } else { "  " },
                Style::default().fg(theme::PRIMARY).bg(base_bg),
            ),
            Span::styled(cat, Style::default().fg(theme::INFO).bg(base_bg)),
            Span::styled(" ", Style::default().bg(base_bg)),
            Span::styled(title, title_style),
            Span::styled(" ".repeat(gap), Style::default().bg(base_bg)),
            Span::styled(
                format!(" {shortcut} "),
                Style::default().fg(theme::MUTED).bg(base_bg),
            ),
        ]);
        frame.render_widget(Paragraph::new(line), rect);
        app.clickable_regions.push(ClickableRegion::ActionButton {
            rect,
            action: Action::CommandPaletteExecute(idx),
            modal: true,
        });
    }

    if has_bar {
        let bar = Rect::new(list_area.x + row_w, list_area.y, 1, list_area.height);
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
