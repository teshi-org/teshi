//! Modal, read-only evidence snapshot. Local plaintext lives only in this modal.
//! Closing the modal drops the snapshot without touching history or the card cache.

use crate::run_timeline::{Preview, section_label};
use crate::{
    app::{App, MainTab},
    i18n::t,
    theme,
};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};
use std::time::{Duration, Instant};
use teshi_core::evidence::{Evidence, RunnerSection, Section, SectionContent};
use unicode_width::UnicodeWidthStr;

/// One bounded reader shared by the folded preview, inspector and copy action.
pub(crate) fn section_text(
    section: &RunnerSection,
    root: &std::path::Path,
    id: Option<&str>,
) -> Option<Preview> {
    let mut json = matches!(section.format.as_str(), "json" | "key_value");
    let text = if let Some(src) = &section.source
        && !matches!(section.format.as_str(), "image" | "file")
    {
        let raw = teshi_engine::replay_evidence::read_section(root, id?, &src.path).ok()?;
        if section.format == "json" {
            match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(value) => format!("{value:#}"),
                Err(_) => {
                    json = false;
                    raw
                }
            }
        } else {
            section.file_text(raw)?
        }
    } else {
        Section {
            title: &section.title,
            content: SectionContent::Custom(section),
        }
        .text()
    };
    Some(Preview { text, json })
}

struct Page {
    json: bool,
    title: String,
    text: String,
    file: Option<RunnerSection>,
}

pub(crate) struct Inspector {
    origin: ((usize, usize), usize),
    expires: Option<Instant>,
    title: String,
    sections: Vec<Page>,
    run: Option<(std::path::PathBuf, String)>,
    body: String,
    json: bool,
    section: usize,
    offsets: Vec<usize>,
    row: usize,
    column: usize,
    query: String,
    /// Whether the search field owns printable keys.
    pub(crate) searching: bool,
    notice: String,
    buttons: Vec<(Rect, KeyCode)>,
    panel: Rect,
    body_height: u16,
}

impl Inspector {
    pub(crate) fn new(app: &App, evidence: Evidence<'_>, private: bool) -> Self {
        Self::open(app, evidence, private, None)
    }

    pub(crate) fn open(
        app: &App,
        evidence: Evidence<'_>,
        private: bool,
        target: Option<usize>,
    ) -> Self {
        let mut inspector = Self {
            origin: (app.current_detail_key(), app.explore_selected_step),
            expires: private.then(|| Instant::now() + Duration::from_secs(30)),
            title: evidence.title,
            run: app
                .current_detail()
                .and_then(|d| d.timeline.run_id.clone())
                .map(|id| (app.project.root_dir.clone(), id)),
            body: String::new(),
            json: false,
            sections: evidence
                .sections
                .iter()
                .map(|s| Page {
                    title: match s.content {
                        SectionContent::Custom(section) => section_label(section).into(),
                        _ => s.title.into(),
                    },
                    json: match s.content {
                        SectionContent::Json(_) | SectionContent::KeyValue(_) => true,
                        SectionContent::Custom(section) => {
                            matches!(section.format.as_str(), "json" | "key_value")
                        }
                        _ => false,
                    },
                    text: s.text(),
                    file: match s.content {
                        SectionContent::Custom(section) if section.source.is_some() => {
                            Some(section.clone())
                        }
                        _ => None,
                    },
                })
                .collect(),
            section: 0,
            offsets: Vec::new(),
            row: 0,
            column: 0,
            query: String::new(),
            searching: false,
            notice: String::new(),
            buttons: Vec::new(),
            panel: Rect::default(),
            body_height: 0,
        };
        // Keep the runner's section order, but land on the first failed comparison.
        let failure = evidence
            .sections
            .iter()
            .enumerate()
            .find_map(|(section, page)| {
                if let SectionContent::Custom(s) = page.content
                    && s.format == "assertions"
                {
                    return s
                        .data
                        .as_array()?
                        .iter()
                        .position(|check| check["passed"] == false)
                        .map(|row| (section, row));
                }
                let SectionContent::Assertions(items) = page.content else {
                    return None;
                };
                items
                    .iter()
                    .position(|item| !item.passed)
                    .map(|row| (section, row))
            });
        let (section, row) = failure
            .filter(|(section, _)| target.is_none_or(|index| index == *section))
            .unwrap_or((target.unwrap_or_default(), 0));
        inspector.select(section);
        inspector.row = row.min(inspector.offsets.len() - 1);
        inspector
    }

    pub(crate) fn private(&self) -> bool {
        self.expires.is_some()
    }

    fn select(&mut self, index: usize) {
        self.select_inner(index, true);
    }

    fn select_inner(&mut self, index: usize, clear_query: bool) {
        self.section = index;
        let page = &self.sections[index];
        self.json = page.json;
        self.body = match &page.file {
            Some(section) if !matches!(section.format.as_str(), "image" | "file") => {
                let preview = self
                    .run
                    .as_ref()
                    .and_then(|(root, id)| section_text(section, root, Some(id)));
                if let Some(preview) = preview {
                    self.json = preview.json;
                    preview.text
                } else {
                    self.json = false;
                    format!("{}\n{}", page.text, t("evidence.unavailable"))
                }
            }
            _ => page.text.clone(),
        };
        let body = &self.body;
        self.offsets.clear();
        self.offsets.push(0);
        self.offsets
            .extend(body.match_indices('\n').map(|(i, _)| i + 1));
        self.row = 0;
        self.column = 0;
        if clear_query {
            self.query.clear();
        }
        self.notice.clear();
    }

    fn line(&self, row: usize) -> &str {
        let body = &self.body;
        let end = self.offsets.get(row + 1).copied().unwrap_or(body.len());
        body[self.offsets[row]..end].trim_end_matches(['\r', '\n'])
    }

    fn find_in_current_range(
        &self,
        rows: impl Iterator<Item = usize>,
        query: &str,
    ) -> Option<(usize, usize)> {
        for index in rows {
            let line = self.line(index).to_lowercase();
            if let Some(pos) = line.find(query) {
                return Some((index, line[..pos].chars().count().saturating_sub(8)));
            }
        }
        None
    }

    fn find_from(&mut self, direction: isize) {
        if self.query.is_empty() {
            return;
        }
        let query = self.query.to_lowercase();
        let count = self.offsets.len();
        if self.sections.len() <= 1 {
            let rows = (0..count).map(|i| {
                if direction < 0 {
                    (self.row + count - 1 - i) % count
                } else {
                    (self.row + direction as usize + i) % count
                }
            });
            if let Some((row, col)) = self.find_in_current_range(rows, &query) {
                self.row = row;
                self.column = col;
                self.notice.clear();
                return;
            }
            self.notice = t("inspect.no_match").into();
            return;
        }
        // Multi-section: first search the rest of the current section in `direction`.
        let first_pass = if direction < 0 {
            self.find_in_current_range((0..self.row).rev(), &query)
        } else {
            let start = (self.row + direction as usize).min(count);
            self.find_in_current_range(start..count, &query)
        };
        if let Some((row, col)) = first_pass {
            self.row = row;
            self.column = col;
            self.notice.clear();
            return;
        }
        // Next scan sibling sections in direction order, keeping the query.
        let origin_section = self.section;
        let origin_row = self.row;
        let origin_col = self.column;
        let sec_count = self.sections.len();
        for step in 1..sec_count {
            let next_sec = if direction < 0 {
                (origin_section + sec_count - step) % sec_count
            } else {
                (origin_section + step) % sec_count
            };
            self.select_inner(next_sec, false);
            let rows_len = self.offsets.len();
            let found = if direction < 0 {
                self.find_in_current_range((0..rows_len).rev(), &query)
            } else {
                self.find_in_current_range(0..rows_len, &query)
            };
            if let Some((row, col)) = found {
                self.row = row;
                self.column = col;
                self.notice = format!(
                    "Section {} / {} ({})",
                    next_sec + 1,
                    sec_count,
                    self.sections[next_sec].title
                );
                return;
            }
        }
        // Wrap around the remaining half of the origin section.
        self.select_inner(origin_section, false);
        let wrap_found = if direction < 0 {
            self.find_in_current_range((origin_row..self.offsets.len()).rev(), &query)
        } else {
            let end = (origin_row + direction as usize).min(self.offsets.len());
            self.find_in_current_range(0..end, &query)
        };
        if let Some((row, col)) = wrap_found {
            self.row = row;
            self.column = col;
            self.notice.clear();
            return;
        }
        self.row = origin_row;
        self.column = origin_col;
        self.notice = t("inspect.no_match").into();
    }

    /// Draw the evidence as a centered modal card and rebuild pointer targets for this frame only.
    pub(crate) fn render(&mut self, frame: &mut Frame<'_>, area: Rect) -> Rect {
        self.buttons.clear();
        const INSPECTOR_SPEC: crate::ui::overlay::OverlaySpec =
            crate::ui::overlay::OverlaySpec::viewer(90, 50, 140, 85, 10, 48);
        let panel = INSPECTOR_SPEC.rect(area, (0, 0));
        self.panel = panel;
        self.body_height = 0;
        if panel.width < 12 || panel.height < 5 {
            return panel;
        }
        crate::ui::dialog::dim_backdrop(frame, area);
        frame.render_widget(Clear, panel);

        let label = if self.private() {
            t("inspect.private")
        } else {
            t("inspect.title")
        };
        let title_text = format!(
            " {label} | {} ",
            crate::ui::truncate_middle(
                &self.title,
                (panel.width as usize).saturating_sub(label.width() + 7)
            )
        );
        let block = if self.private() {
            theme::dialog_block(
                Line::styled(
                    title_text,
                    theme::status_style(crate::app::RunStatus::Failed),
                ),
                true,
            )
        } else {
            theme::dialog_block(title_text, false)
        };
        let inner = block.inner(panel);
        frame.render_widget(block, panel);
        if inner.width == 0 || inner.height < 3 {
            return panel;
        }

        let line = |y| Rect::new(inner.x, y, inner.width, 1);
        frame.render_widget(
            Paragraph::new(format!(
                " {} / {}  {}   {} {} / {}",
                self.section + 1,
                self.sections.len(),
                self.sections[self.section].title,
                t("inspect.line"),
                self.row + 1,
                self.offsets.len()
            ))
            .style(theme::muted()),
            line(inner.y),
        );
        let extent = inner.height - 2;
        self.body_height = extent;
        let bar = self.offsets.len() > extent as usize && inner.width > 1;
        let cols = inner.width.saturating_sub(u16::from(bar));
        let mut can_pan = self.column > 0;
        for (y, row) in (inner.y + 1..inner.bottom() - 1).zip(self.row..self.offsets.len()) {
            if self.json {
                let mut line =
                    crate::json_highlight::line(self.line(row), self.column, cols as usize);
                can_pan |= line.width() > cols as usize;
                if !self.query.is_empty() {
                    line = crate::ui::highlight_line_matches(line, &self.query, row == self.row);
                }
                frame.render_widget(Paragraph::new(line), Rect::new(inner.x, y, cols, 1));
                continue;
            }
            let text = self
                .line(row)
                .chars()
                .skip(self.column)
                .take(cols as usize + 1)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>();
            can_pan |= text.width() > cols as usize;
            let failed = text.starts_with("✗ ");
            let style = if failed {
                theme::status_style(crate::app::RunStatus::Failed)
            } else {
                Style::default()
            };
            let line = if self.query.is_empty() {
                Line::styled(text, style)
            } else {
                crate::ui::highlight_line_matches(
                    Line::styled(text, style),
                    &self.query,
                    row == self.row,
                )
            };
            frame.render_widget(Paragraph::new(line), Rect::new(inner.x, y, cols, 1));
        }
        if bar {
            theme::paint_scrollbar(
                frame.buffer_mut(),
                Rect::new(inner.right() - 1, inner.y + 1, 1, extent),
                self.offsets.len(),
                self.row,
                theme::ScrollAxis::Vertical,
                theme::ThumbState::Idle,
            );
        }
        let footer = line(inner.bottom() - 1);
        let hint = if self.searching {
            // Keep the end of a long search visible while typing.
            let mut remaining = inner.width.saturating_sub(3) as usize;
            let mut start = self.query.len();
            for (i, ch) in self.query.char_indices().rev() {
                let width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                if width > remaining {
                    break;
                }
                remaining -= width;
                start = i;
            }
            Line::raw(format!(" /{}▏", &self.query[start..]))
        } else if !self.notice.is_empty() {
            Line::raw(self.notice.clone())
        } else {
            let mut spans = Vec::new();
            let mut x = footer.x;
            let private = self.private();
            let mut hint = |key: &'static str, desc: &'static str, code: KeyCode| {
                let width = (key.width() + desc.width() + 3) as u16;
                if x.saturating_add(width) <= footer.right() {
                    // Both halves of a direction pair are real pointer targets.
                    let rect = Rect::new(x, footer.y, width, 1);
                    match code {
                        KeyCode::Down | KeyCode::Right => {
                            let (left, right) = if code == KeyCode::Down {
                                (KeyCode::Down, KeyCode::Up)
                            } else {
                                (KeyCode::Left, KeyCode::Right)
                            };
                            self.buttons.push((Rect::new(x, footer.y, 3, 1), left));
                            self.buttons
                                .push((Rect::new(x + 3, footer.y, width - 3, 1), right));
                        }
                        _ => self.buttons.push((rect, code)),
                    }
                    spans.push(Span::raw(" "));
                    spans.extend(theme::key_hint(key, " "));
                    spans.push(Span::raw(desc));
                    spans.push(Span::raw(" "));
                    x += width;
                }
            };
            hint("Esc", t("inspect.back"), KeyCode::Esc);
            if self.sections.len() > 1 {
                hint("Tab", t("inspect.section"), KeyCode::Tab);
            }
            hint("/", t("inspect.search"), KeyCode::Char('/'));
            if !self.query.is_empty() {
                hint("n", t("inspect.next"), KeyCode::Char('n'));
            }
            if private {
                hint("p", t("inspect.hide"), KeyCode::Char('p'));
            } else if self.sections[self.section]
                .file
                .as_ref()
                .is_some_and(|s| s.format == "image")
            {
                hint("o", t("inspect.image"), KeyCode::Char('o'));
            } else {
                hint("y", t("inspect.copy"), KeyCode::Char('y'));
            }
            if self.offsets.len() > 1 {
                hint("j/k", t("inspect.scroll"), KeyCode::Down);
            }
            if can_pan {
                hint("←/→", t("inspect.pan"), KeyCode::Right);
            }
            Line::from(spans)
        };
        frame.render_widget(
            Paragraph::new(hint)
                .style(Style::default().bg(theme::FOOTER_BG).fg(theme::FOOTER_DESC)),
            footer,
        );
        panel
    }
}

impl App {
    pub(crate) fn inspector_private(&self) -> bool {
        self.run_inspector.as_ref().is_some_and(Inspector::private)
    }

    pub(crate) fn expire_inspector(&mut self) -> bool {
        if self.run_inspector.as_ref().is_some_and(|view| {
            self.active_tab != MainTab::Explore
                || view.origin != (self.current_detail_key(), self.explore_selected_step)
                || view.expires.is_some_and(|deadline| {
                    Instant::now() >= deadline || self.current_detail().is_none_or(|d| d.historical)
                })
        }) {
            self.run_inspector = None;
            return true;
        }
        false
    }

    /// Consume modal input before normal shortcuts, paste, and mouse coalescing.
    pub(crate) fn inspector_event(&mut self, event: &Event) -> bool {
        let Some(view) = &mut self.run_inspector else {
            return false;
        };
        let clicked;
        let event = if let Event::Mouse(mouse) = event
            && mouse.kind == MouseEventKind::Down(MouseButton::Left)
        {
            let pos = Position::new(mouse.column, mouse.row);
            if let Some((_, code)) = view.buttons.iter().find(|(rect, _)| rect.contains(pos)) {
                clicked = Event::Key(KeyEvent::new(*code, KeyModifiers::NONE));
                &clicked
            } else if !view.panel.is_empty() && !view.panel.contains(pos) {
                // Clicking the dimmed backdrop outside the modal card closes it.
                self.run_inspector = None;
                return true;
            } else {
                event
            }
        } else {
            event
        };
        let page = usize::from(if view.body_height > 0 {
            view.body_height
        } else {
            self.terminal_rows.saturating_sub(4)
        })
        .max(1);
        let count = view.sections.len();
        let mut delta = 0;
        match event {
            Event::Resize(..) => return false,
            Event::Paste(text) if view.searching => {
                view.query.push_str(&crate::single_line_paste(text))
            }
            Event::FocusLost if view.private() => self.run_inspector = None,
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollDown => delta = 3,
                MouseEventKind::ScrollUp => delta = -3,
                _ => {}
            },
            Event::Key(KeyEvent {
                kind: KeyEventKind::Release,
                ..
            }) => {}
            Event::Key(key) => {
                view.notice.clear();
                if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                    self.run_inspector = None;
                } else if view.searching {
                    match key.code {
                        KeyCode::Esc => view.searching = false,
                        KeyCode::Enter => {
                            view.searching = false;
                            view.find_from(0);
                        }
                        KeyCode::Backspace => {
                            view.query.pop();
                        }
                        KeyCode::Char(c) => view.query.push(c),
                        _ => {}
                    }
                } else {
                    match key.code {
                        KeyCode::Esc | KeyCode::Char('q') => self.run_inspector = None,
                        KeyCode::Char('p') if view.private() => self.run_inspector = None,
                        KeyCode::Tab => view.select((view.section + 1) % count),
                        KeyCode::BackTab => view.select((view.section + count - 1) % count),
                        KeyCode::Char('j') | KeyCode::Down => delta = 1,
                        KeyCode::Char('k') | KeyCode::Up => delta = -1,
                        KeyCode::PageDown => delta = page as isize,
                        KeyCode::PageUp => delta = -(page as isize),
                        KeyCode::Home => {
                            view.row = 0;
                            view.column = 0;
                        }
                        KeyCode::End => view.row = view.offsets.len().saturating_sub(page),
                        KeyCode::Left => view.column = view.column.saturating_sub(8),
                        KeyCode::Right => {
                            view.column = (view.column + 8).min(
                                (view.row..(view.row + page).min(view.offsets.len()))
                                    .map(|row| view.line(row).chars().count())
                                    .max()
                                    .unwrap_or(0)
                                    .saturating_sub(1),
                            )
                        }
                        KeyCode::Char('/') => {
                            view.query.clear();
                            view.searching = true;
                        }
                        KeyCode::Char('n') => view.find_from(1),
                        KeyCode::Char('N') => view.find_from(-1),
                        KeyCode::Char('o') if !view.private() => {
                            let path = view.sections[view.section]
                                .file
                                .as_ref()
                                .filter(|s| s.format == "image")
                                .and_then(|s| s.source.as_ref())
                                .zip(view.run.as_ref())
                                .and_then(|(src, (root, id))| {
                                    teshi_engine::replay_evidence::section_file(root, id, &src.path)
                                        .ok()
                                });
                            if let Some(path) = path {
                                self.run_inspector = None;
                                self.open_detail_image(path);
                            } else {
                                view.notice = "Image unavailable".into();
                            }
                        }
                        KeyCode::Char('y') if !view.private() => {
                            let text = view.body.clone();
                            self.copy_inspector_section(&text);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if let Some(view) = &mut self.run_inspector {
            view.row = view
                .row
                .saturating_add_signed(delta)
                .min(view.offsets.len() - 1);
        }
        true
    }

    pub(crate) fn copy_notice(&mut self, ok: bool) {
        if let Some(view) = &mut self.run_inspector {
            view.notice = if ok { "Copied section" } else { "Copy failed" }.into();
        }
    }
}

/// Build a POSIX shell example using only the runner's public, masked snapshot.
/// This never invokes a shell. Reject control characters and curl file indirection.
pub(crate) fn curl_example(ex: &teshi_core::HttpExchange) -> Option<String> {
    fn quote(input: &str) -> Option<String> {
        (!input.chars().any(char::is_control))
            .then(|| format!("'{}'", input.replace('\'', "'\\''")))
    }
    if !ex.redacted
        || !(ex.url.starts_with("https://") || ex.url.starts_with("http://"))
        || ex.method.is_empty()
        || !ex
            .method
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || b == b'-')
    {
        return None;
    }
    let mut cmd = format!(
        "curl --globoff --request {} --url {}",
        quote(&ex.method)?,
        quote(&ex.url)?
    );
    if let Some(map) = ex.request_headers.as_object() {
        for (name, value) in map {
            if name.starts_with('@') || name.contains(':') {
                return None;
            }
            if ["content-length", "host", "transfer-encoding"]
                .iter()
                .any(|key| key.eq_ignore_ascii_case(name))
            {
                continue;
            }
            let header = format!("{name}: {}", value.as_str()?);
            cmd.push_str(&format!(" --header {}", quote(&header)?));
        }
    }
    if !ex.request_body.is_null() {
        let body = match &ex.request_body {
            serde_json::Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        cmd.push_str(&format!(" --data-raw {}", quote(&body)?));
    }
    Some(cmd)
}

#[cfg(test)]
#[test]
fn curl_copy_requires_a_public_exchange_and_quotes_shell_arguments() {
    let mut ex = teshi_core::HttpExchange::from_value(&serde_json::json!({
        "exchange_id":"ex","method":"POST","url":"https://example.test/login",
        "request_headers":{"Authorization":"***"},"request_body":"@a'b"
    }))
    .unwrap();
    assert!(curl_example(&ex).is_none());
    ex.redacted = true;
    let cmd = curl_example(&ex).unwrap();
    assert!(cmd.contains("--data-raw '@a'\\''b'"));
    assert!(cmd.contains("Authorization: ***"));
    ex.request_headers = serde_json::json!({"@file":"x"});
    assert!(curl_example(&ex).is_none());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_reaches_long_lines_beyond_the_preview() {
        let app = App::from_args().unwrap();
        let body = format!("{}{}needle", "line\n".repeat(100), "a".repeat(600));
        let mut view = Inspector::new(&app, Evidence::log(None, &body), false);
        view.query = "NEEDLE".into();
        view.find_from(0);
        assert_eq!((view.row, view.column), (100, 592));
        view.query = "LiNe".into();
        view.find_from(-1);
        assert_eq!((view.row, view.column), (99, 0));
    }

    #[test]
    fn plaintext_snapshot_drops_on_timeout_and_step_change() {
        let mut app = App::from_args().unwrap();
        app.active_tab = MainTab::Explore;
        let mut view = Inspector::new(&app, Evidence::log(None, "private"), true);
        view.expires = Some(Instant::now());
        app.run_inspector = Some(view);
        assert!(app.expire_inspector());
        assert!(app.run_inspector.is_none());
        app.run_inspector = Some(Inspector::new(&app, Evidence::log(None, "private"), true));
        app.explore_selected_step += 1;
        assert!(app.expire_inspector());
        assert!(app.run_inspector.is_none());
    }

    #[test]
    fn cross_section_search_jumps_and_preserves_query_with_highlight() {
        let app = App::from_args().unwrap();
        let evidence = Evidence {
            title: "Multi-section".into(),
            failed: false,
            step_id: None,
            sections: vec![
                Section {
                    title: "Request",
                    content: SectionContent::Text("first section alpha\nsecond line"),
                },
                Section {
                    title: "Response",
                    content: SectionContent::Text("response header\nstatus token-beta ok"),
                },
            ],
        };
        let mut view = Inspector::new(&app, evidence, false);
        assert_eq!(view.section, 0);
        view.query = "TOKEN-BETA".into();
        view.find_from(0);
        assert_eq!(view.section, 1, "search must advance into section 2");
        assert_eq!(view.row, 1);
        assert_eq!(view.query, "TOKEN-BETA", "cross-section jump keeps query");
        assert!(view.notice.contains("2 / 2"), "notice={}", view.notice);

        // Reverse search back into section 1.
        view.query = "alpha".into();
        view.find_from(-1);
        assert_eq!(view.section, 0);
        assert_eq!(view.row, 0);
    }
}
