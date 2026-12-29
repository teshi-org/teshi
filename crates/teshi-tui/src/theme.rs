//! Shared chrys-derived palette and component styles for the terminal UI.
//!
//! Values follow the default `chrys` theme (a Dracula-inspired purple palette).
//! Like iCode's `MainScreen { background: $background }`, the UI paints every
//! screen cell with [`SCREEN_BG`] and [`FG`] before drawing, so the palette reads
//! the same in any terminal profile instead of inheriting the terminal's own
//! colours. Component surfaces such as selection, chips, footers, overlays, code
//! and diff tints layer on top of that screen surface.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders};

use crate::app::RunStatus;
use teshi_core::git::DiffStatus;

/// Maps existing named MindMap highlight rules onto the shared palette.
pub(crate) fn highlight_color(color: teshi_core::mindmap::HighlightColor) -> Color {
    use teshi_core::mindmap::HighlightColor;
    match color {
        HighlightColor::Red => ERROR,
        HighlightColor::Green => SUCCESS,
        HighlightColor::Yellow => WARNING,
        HighlightColor::Blue => SECONDARY,
        HighlightColor::Magenta => ACCENT,
        HighlightColor::Cyan => PRIMARY,
        HighlightColor::White => FG,
        HighlightColor::Black => CHIP_FG,
    }
}

/// Maps a stored requirement tag color onto the shared palette.
///
/// Mirrors [`highlight_color`] so a color name reads the same in MindMap
/// highlights and requirement tags.
pub(crate) fn tag_color(color: teshi_core::authoring::RequirementTagColor) -> Color {
    use teshi_core::authoring::RequirementTagColor;
    match color {
        RequirementTagColor::Red => ERROR,
        RequirementTagColor::Green => SUCCESS,
        RequirementTagColor::Blue => SECONDARY,
        RequirementTagColor::Yellow => WARNING,
        RequirementTagColor::Magenta => ACCENT,
        RequirementTagColor::Cyan => PRIMARY,
        RequirementTagColor::Gray => MUTED,
    }
}

/// Main brand color: headings, focused borders, bullets, links.
pub(crate) const PRIMARY: Color = Color::Rgb(0xAF, 0x87, 0xFF);
/// Subdued primary for quote bars and other low-emphasis brand accents.
pub(crate) const PRIMARY_MUTED: Color = Color::Rgb(0x87, 0x5F, 0xAF);
/// Secondary brand color used for horizontal rules.
pub(crate) const SECONDARY: Color = Color::Rgb(0x5F, 0x5F, 0xAF);
/// Accent color for user messages, the input box, and the thinking spinner.
pub(crate) const ACCENT: Color = Color::Rgb(0xFF, 0x87, 0xD7);
/// Success state: assistant rail, completed tools, added diff lines.
pub(crate) const SUCCESS: Color = Color::Rgb(0x5F, 0xFF, 0x87);
/// Warning state: inline code, pending work, modified diff lines.
pub(crate) const WARNING: Color = Color::Rgb(0xFF, 0xAF, 0x5F);
/// Unsent draft marker in a chat sidebar card.
pub(crate) const DRAFT_YELLOW: Color = Color::Rgb(0xF1, 0xFA, 0x8C);
/// Error state: failed tools, deleted diff lines, error messages.
pub(crate) const ERROR: Color = Color::Rgb(0xFF, 0x5F, 0x5F);
/// Informational cyan accent for navigation, search, MindMap, and edit cues.
pub(crate) const INFO: Color = Color::Rgb(0x5F, 0xD7, 0xFF);
/// Default emphasized foreground (headings H4/H5).
pub(crate) const FG: Color = Color::Rgb(0xEE, 0xEE, 0xEE);
/// Muted foreground for hints, labels, and secondary metadata.
pub(crate) const MUTED: Color = Color::Rgb(0x94, 0x94, 0x94);
/// Quiet border color for unfocused panels and table rules.
pub(crate) const BORDER: Color = Color::Rgb(0x5F, 0x5F, 0x5F);
/// Solid screen surface behind every component, matching iCode's `background`
/// (`chrys` uses the same `#1C1C1C` for background, surface and panel).
///
/// [`crate::ui::render`] paints it under the whole frame so the content keeps its
/// contrast whatever the terminal profile's own background is.
pub(crate) const SCREEN_BG: Color = Color::Rgb(0x1C, 0x1C, 0x1C);
/// Subtle purple-tinted header bar behind the top tab strip and project switcher.
pub(crate) const TOPBAR_BG: Color = Color::Rgb(0x24, 0x20, 0x2E);
/// Resting surface for neutral clickable pill buttons inside pane strips.
pub(crate) const ACTION_CHIP_BG: Color = Color::Rgb(0x31, 0x2C, 0x3E);
/// Tinted surface for primary clickable action pills.
pub(crate) const ACTION_CHIP_PRIMARY_BG: Color = Color::Rgb(0x35, 0x2B, 0x4D);
/// Tinted surface for constructive/run/approve clickable action pills.
pub(crate) const ACTION_CHIP_SUCCESS_BG: Color = Color::Rgb(0x1E, 0x38, 0x2A);
/// Tinted surface for informational/edit/view clickable action pills.
pub(crate) const ACTION_CHIP_INFO_BG: Color = Color::Rgb(0x1E, 0x32, 0x42);
/// Tinted surface for caution/filter/detail clickable action pills.
pub(crate) const ACTION_CHIP_WARNING_BG: Color = Color::Rgb(0x3D, 0x2E, 0x1E);
/// Tinted surface for destructive/reject/close clickable action pills.
pub(crate) const ACTION_CHIP_DANGER_BG: Color = Color::Rgb(0x3E, 0x21, 0x26);
/// Surface color for code fences and blockquotes.
pub(crate) const BLOCK_BG: Color = Color::Rgb(0x30, 0x30, 0x30);
/// Subtle user-message surface, restricted to the chat transcript.
pub(crate) const CHAT_USER_BG: Color = Color::Rgb(0x2B, 0x24, 0x2E);
/// Quiet purple surface for chat selectors and the selected conversation.
pub(crate) const CHAT_CHIP_BG: Color = Color::Rgb(0x33, 0x2C, 0x41);
/// Scrollbar thumb color.
pub(crate) const SCROLL_THUMB: Color = Color::Rgb(0x58, 0x58, 0x58);
/// Fill behind a scrollbar thumb, matching iCode's `scrollbar-background` so a
/// bar reads as a dark strip beside the content it scrolls.
pub(crate) const SCROLL_TRACK_BG: Color = Color::Rgb(0x1C, 0x1C, 0x1C);
/// Scrollbar thumb under the pointer. Lifted by the same headroom as
/// [`hover_fill`], because the track fill has no glyph to brighten.
pub(crate) const SCROLL_THUMB_HOVER: Color = Color::Rgb(0x76, 0x76, 0x76);
/// Scrollbar thumb while it is being dragged.
pub(crate) const SCROLL_THUMB_ACTIVE: Color = Color::Rgb(0x80, 0x80, 0x80);
/// Background of the selected row in lists and option pickers.
pub(crate) const CURSOR_BG: Color = Color::Rgb(0x87, 0x87, 0xD7);
/// Foreground of the selected row in lists and option pickers.
pub(crate) const CURSOR_FG: Color = Color::Rgb(0x30, 0x30, 0x30);
/// Foreground used on solid-colored chips such as the approval badge.
pub(crate) const CHIP_FG: Color = Color::Rgb(0x1C, 0x1C, 0x1C);

/// Full-width footer strip.
pub(crate) const FOOTER_BG: Color = Color::Rgb(0x26, 0x26, 0x26);
/// Footer hint descriptions.
pub(crate) const FOOTER_DESC: Color = Color::Rgb(0xD0, 0xD0, 0xD0);
/// Active tab surface.
pub(crate) const TAB_ACTIVE_BG: Color = Color::Rgb(0x41, 0x37, 0x55);
/// Inactive tabs and continuation keywords.
pub(crate) const TAB_INACTIVE: Color = Color::Rgb(0xB2, 0xB2, 0xB2);
/// Selection retained outside the focused widget.
pub(crate) const SELECTION_INACTIVE_BG: Color = Color::Rgb(0x44, 0x44, 0x44);
/// Neutral surface behind the conversation sidebar.
pub(crate) const SIDEBAR_BG: Color = Color::Rgb(0x22, 0x22, 0x22);
/// Selected conversation surface when keyboard focus is elsewhere.
pub(crate) const SIDEBAR_ACTIVE_BG: Color = SELECTION_INACTIVE_BG;
/// Surface for the keyboard-focused conversation.
pub(crate) const SIDEBAR_FOCUSED_BG: Color = Color::Rgb(0x50, 0x50, 0x50);
/// Surface tinted under the pointer for clickable regions.
pub(crate) const HOVER_BG: Color = Color::Rgb(0x3A, 0x3A, 0x3A);
/// Selected editor text.
pub(crate) const EDITOR_SELECTION_BG: Color = Color::Rgb(0x5F, 0x5F, 0x87);
/// Current preview line surface.
pub(crate) const CURRENT_LINE_BG: Color = Color::Rgb(0x30, 0x30, 0x30);
/// Overlay and toast surface.
pub(crate) const OVERLAY_BG: Color = Color::Rgb(0x3A, 0x3A, 0x3A);
/// Confirmation dialog surface, matching iCode's `surface`: a dark card that
/// lets the border, title and buttons carry the hierarchy.
pub(crate) const DIALOG_BG: Color = Color::Rgb(0x1C, 0x1C, 0x1C);
/// Resting fill of a warning button (iCode `warning-muted`).
pub(crate) const WARNING_MUTED: Color = Color::Rgb(0xD7, 0x87, 0x5F);
/// Resting fill of a destructive button (iCode `error-muted`).
pub(crate) const ERROR_MUTED: Color = Color::Rgb(0xD7, 0x5F, 0x5F);
/// Gherkin string literals.
pub(crate) const SYNTAX_STRING: Color = Color::Rgb(0xD7, 0xAF, 0x87);

/// Foreground for registered workspace names in chat-sidebar group headers.
pub(crate) fn sidebar_workspace_fg(index: usize) -> Color {
    const COLORS: [Color; 5] = [
        Color::Rgb(0xC7, 0xAE, 0xFF),
        INFO,
        SUCCESS,
        SYNTAX_STRING,
        ACCENT,
    ];
    COLORS[index % COLORS.len()]
}

/// Rounded panel chrome; callers retain their existing interior geometry.
pub(crate) fn panel_block<'a>(title: impl Into<Line<'a>>, focused: bool) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if focused { PRIMARY } else { BORDER }))
        .title(title)
        .title_style(Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD))
}

/// Popup chrome; the caller must clear the destination before rendering.
pub(crate) fn popup_block<'a>(title: impl Into<Line<'a>>) -> Block<'a> {
    panel_block(title, true).style(Style::default().bg(OVERLAY_BG))
}

/// Confirmation dialog chrome: a quiet border on the dark dialog surface, or a
/// warning border when the decision is destructive. The caller clears first.
pub(crate) fn dialog_block<'a>(title: impl Into<Line<'a>>, warning: bool) -> Block<'a> {
    let (border, title_fg) = if warning {
        (WARNING, WARNING)
    } else {
        (BORDER, PRIMARY)
    };
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .title(title)
        .title_style(Style::default().fg(title_fg).add_modifier(Modifier::BOLD))
        .style(Style::default().bg(DIALOG_BG).fg(FG))
}

/// Semantic role of a dialog button, mirroring iCode's button variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonTone {
    /// The constructive choice, such as Save or Close.
    Primary,
    /// The cautious way out, such as Cancel or Keep running.
    Warning,
    /// The irreversible choice, such as Delete or Quit with unsaved changes.
    Danger,
    /// A secondary edit that keeps the dialog open, such as Toggle or Color.
    Neutral,
}

/// Fill of a dialog button. The focused button, the one Enter or the arrow
/// selection activates, uses the full semantic color; others rest muted.
pub(crate) fn button_fill(tone: ButtonTone, focused: bool) -> Color {
    match (tone, focused) {
        (ButtonTone::Primary, false) => PRIMARY_MUTED,
        (ButtonTone::Primary, true) => PRIMARY,
        (ButtonTone::Warning, false) => WARNING_MUTED,
        (ButtonTone::Warning, true) => WARNING,
        (ButtonTone::Danger, false) => ERROR_MUTED,
        (ButtonTone::Danger, true) => ERROR,
        (ButtonTone::Neutral, false) => SELECTION_INACTIVE_BG,
        (ButtonTone::Neutral, true) => BORDER,
    }
}

/// Label style of a dialog button: dark bold text on semantic fills, and the
/// default foreground on the gray neutral fill where dark text would vanish.
pub(crate) fn button_style(tone: ButtonTone, focused: bool) -> Style {
    let fg = if tone == ButtonTone::Neutral {
        FG
    } else {
        CHIP_FG
    };
    Style::default()
        .bg(button_fill(tone, focused))
        .fg(fg)
        .add_modifier(Modifier::BOLD)
}

/// Text field bar in a dialog form; the focused field takes the quiet purple
/// surface so the field that receives typing is visible without a border.
pub(crate) fn input_style(focused: bool) -> Style {
    Style::default()
        .bg(if focused { CHAT_CHIP_BG } else { BLOCK_BG })
        .fg(FG)
}

/// Recolors a cell under a modal backdrop, like iCode's 40% background veil.
///
/// RGB colors are blended toward the dialog surface. A default (`Reset`)
/// foreground is treated as [`FG`]; a default background stays `Reset` so the
/// veil never recolors the screen surface painted beneath it. Other colors are
/// returned unchanged and the caller dims them with a modifier.
pub(crate) fn backdrop_color(color: Color, foreground: bool) -> Option<Color> {
    /// Share of the original color that survives the veil, in percent.
    const KEEP: u16 = 60;
    let blend = |channel: u8, base: u8| {
        ((u16::from(channel) * KEEP + u16::from(base) * (100 - KEEP)) / 100) as u8
    };
    let Color::Rgb(base_r, base_g, base_b) = DIALOG_BG else {
        return None;
    };
    match color {
        Color::Rgb(r, g, b) => Some(Color::Rgb(
            blend(r, base_r),
            blend(g, base_g),
            blend(b, base_b),
        )),
        Color::Reset if foreground => backdrop_color(FG, true),
        Color::Reset => Some(Color::Reset),
        _ => None,
    }
}

/// Extends a selected option's fill across its row, including styled metadata.
/// Static buffer of 256 ASCII spaces used by [`spaces_cow`] to avoid per-row
/// heap allocations when padding terminal lines.
const SPACES_256: &str = "                                                                \
                                                                \
                                                                \
                                                                ";

/// Returns `n` ASCII spaces without heap allocation for all widths `<= 256`.
pub(crate) fn spaces_cow(n: usize) -> std::borrow::Cow<'static, str> {
    if n <= SPACES_256.len() {
        std::borrow::Cow::Borrowed(&SPACES_256[..n])
    } else {
        std::borrow::Cow::Owned(" ".repeat(n))
    }
}

pub(crate) fn popup_rows<'a>(lines: Vec<Line<'a>>, width: u16) -> Vec<Line<'a>> {
    lines
        .into_iter()
        .map(|mut line| {
            let background = std::iter::once(line.style.bg)
                .chain(line.spans.iter().map(|span| span.style.bg))
                .flatten()
                .find(|bg| *bg == CURSOR_BG || *bg == SELECTION_INACTIVE_BG);
            if let Some(background) = background {
                let selection = selected_row(background == CURSOR_BG);
                for span in &mut line.spans {
                    span.style = span.style.patch(selection);
                }
                let padding = (width as usize).saturating_sub(line.width());
                if padding > 0 {
                    line.push_span(Span::styled(spaces_cow(padding), selection));
                }
                line.style = selection;
            }
            line
        })
        .collect()
}

/// Popup action badges without altering label text or spacing.
pub(crate) fn action_line(text: &'static str) -> Line<'static> {
    let mut spans = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let Some(end) = rest[start..].find(']').map(|end| start + end + 1) else {
            break;
        };
        spans.push(Span::raw(&rest[..start]));
        spans.push(chip(&rest[start..end], PRIMARY));
        rest = &rest[end..];
    }
    spans.push(Span::styled(rest, muted()));
    Line::from(spans)
}

/// Background for a cell under the pointer. A cell that already carries a fill
/// keeps its hue and is lifted instead of replaced, because that fill pairs with
/// a dedicated foreground (a selected row, a chip) that a flat tint would hide.
/// The screen surface itself is the rest state, so it takes [`HOVER_BG`] whole.
pub(crate) fn hover_fill(bg: Color) -> Color {
    /// Headroom that reads as a distinct hover on a dark terminal without
    /// washing the label out against its own foreground.
    const LIFT: u8 = 0x20;
    match bg {
        Color::Reset | SCREEN_BG => HOVER_BG,
        Color::Rgb(r, g, b) => Color::Rgb(
            r.saturating_add(LIFT),
            g.saturating_add(LIFT),
            b.saturating_add(LIFT),
        ),
        filled => filled,
    }
}

/// Selection fill to apply across the entire row.
pub(crate) fn selected_row(focused: bool) -> Style {
    if focused {
        Style::default()
            .bg(CURSOR_BG)
            .fg(CURSOR_FG)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().bg(SELECTION_INACTIVE_BG).fg(FG)
    }
}

/// Solid badge retaining the caller's exact label.
pub(crate) fn chip<'a>(label: impl Into<std::borrow::Cow<'a, str>>, bg: Color) -> Span<'a> {
    Span::styled(
        label,
        Style::default()
            .bg(bg)
            .fg(CHIP_FG)
            .add_modifier(Modifier::BOLD),
    )
}

/// Semantic accent tone for clickable pill controls inside pane strips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActionTone {
    Neutral,
    Primary,
    Success,
    Info,
    Warning,
    Danger,
}

/// Label and shortcut-key styles for a clickable pill control.
///
/// Each tone pairs a dark tinted pill surface with a high-contrast semantic
/// accent for bracketed shortcut hints, so buttons read immediately as
/// interactive GUI controls while keeping Vim shortcuts discoverable.
pub(crate) fn action_chip_styles(tone: ActionTone) -> (Style, Style) {
    let (bg, accent) = match tone {
        ActionTone::Neutral => (ACTION_CHIP_BG, PRIMARY),
        ActionTone::Primary => (ACTION_CHIP_PRIMARY_BG, PRIMARY),
        ActionTone::Success => (ACTION_CHIP_SUCCESS_BG, SUCCESS),
        ActionTone::Info => (ACTION_CHIP_INFO_BG, INFO),
        ActionTone::Warning => (ACTION_CHIP_WARNING_BG, WARNING),
        ActionTone::Danger => (ACTION_CHIP_DANGER_BG, ERROR),
    };
    let label = Style::default().fg(FG).bg(bg);
    let key = Style::default()
        .fg(accent)
        .bg(bg)
        .add_modifier(Modifier::BOLD);
    (label, key)
}

/// Semantic accent color identifying each top-level tab when active.
pub(crate) fn tab_accent(tab: crate::app::MainTab) -> Color {
    match tab {
        crate::app::MainTab::Explore => PRIMARY,
        crate::app::MainTab::MindMap => INFO,
        crate::app::MainTab::Ai => ACCENT,
        crate::app::MainTab::Requirements => SUCCESS,
        crate::app::MainTab::TestPoints => WARNING,
    }
}

/// Surface style for the top navigation bar.
pub(crate) fn topbar_style() -> Style {
    Style::default().fg(TAB_INACTIVE).bg(TOPBAR_BG)
}

/// Key and description spans retaining the supplied punctuation and spacing.
pub(crate) fn key_hint<'a>(key: &'a str, desc: &'a str) -> Vec<Span<'a>> {
    vec![
        Span::styled(
            key,
            Style::default()
                .fg(PRIMARY)
                .bg(FOOTER_BG)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(desc, Style::default().fg(FOOTER_DESC).bg(FOOTER_BG)),
    ]
}

/// Footer line; paragraph styling should extend its background to the full strip.
pub(crate) fn footer_line(hints: impl IntoIterator<Item = Span<'static>>) -> Line<'static> {
    let mut spans = Vec::new();
    for hint in hints {
        let text = hint.content;
        let mut rest = text.as_ref();
        // Preserve the legacy description-before-key wording and all whitespace.
        while let Some(start) = rest.find('[') {
            let Some(end) = rest[start..].find(']').map(|end| start + end + 1) else {
                break;
            };
            spans.push(Span::styled(
                rest[..start].to_owned(),
                Style::default().fg(FOOTER_DESC),
            ));
            spans.extend(
                key_hint(&rest[start..end], "")
                    .into_iter()
                    .map(|span| Span::styled(span.content.into_owned(), span.style)),
            );
            rest = &rest[end..];
        }
        spans.push(Span::styled(
            rest.to_owned(),
            Style::default().fg(FOOTER_DESC).patch(hint.style),
        ));
    }
    Line::from(spans).style(Style::default().fg(FOOTER_DESC).bg(FOOTER_BG))
}

/// Low-emphasis metadata style.
pub(crate) fn muted() -> Style {
    Style::default().fg(MUTED)
}

/// Semantic run state foreground.
pub(crate) fn status_style(status: RunStatus) -> Style {
    Style::default().fg(match status {
        RunStatus::Idle | RunStatus::Queued => MUTED,
        RunStatus::NotStarted => WARNING,
        RunStatus::Running => WARNING,
        RunStatus::Passed => SUCCESS,
        RunStatus::Failed => ERROR,
        RunStatus::Skipped => BORDER,
        // Distinct from both a failure and an intentional skip.
        RunStatus::Blocked => SECONDARY,
    })
}

/// Semantic diff foreground without imposing a background on unchanged rows.
pub(crate) fn diff_style(kind: DiffStatus) -> Style {
    Style::default().fg(match kind {
        DiffStatus::Added => SUCCESS,
        DiffStatus::Modified => WARNING,
        DiffStatus::Deleted => ERROR,
        DiffStatus::Unchanged => MUTED,
    })
}

/// Highlight style for in-pane `/` search matches (`active` = currently focused match).
pub(crate) fn search_match_style(active: bool) -> Style {
    if active {
        Style::default()
            .fg(SCREEN_BG)
            .bg(WARNING)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(FG)
            .bg(TAB_ACTIVE_BG)
            .add_modifier(Modifier::BOLD)
    }
}

/// Resolved runtime theme applied to the rendered frame buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EffectiveTheme {
    Dark,
    Light,
    HighContrast,
    Ansi,
    NoColor,
}

/// Resolves a user [`teshi_engine::UiThemePreference`] against the `NO_COLOR`
/// environment convention (<https://no-color.org/>).
pub(crate) fn resolve_theme(pref: teshi_engine::UiThemePreference) -> EffectiveTheme {
    match pref {
        teshi_engine::UiThemePreference::Auto => {
            if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
                EffectiveTheme::NoColor
            } else {
                EffectiveTheme::Dark
            }
        }
        teshi_engine::UiThemePreference::Dark => EffectiveTheme::Dark,
        teshi_engine::UiThemePreference::Light => EffectiveTheme::Light,
        teshi_engine::UiThemePreference::HighContrast => EffectiveTheme::HighContrast,
        teshi_engine::UiThemePreference::Ansi => EffectiveTheme::Ansi,
        teshi_engine::UiThemePreference::NoColor => EffectiveTheme::NoColor,
    }
}

/// Applies the active non-default theme across the painted frame buffer in one
/// pass so every pane, modal, scrollbar, and highlight stays consistent while
/// keeping the default Dark theme zero-overhead.
pub(crate) fn apply_frame_theme(buf: &mut ratatui::buffer::Buffer, theme: EffectiveTheme) {
    if theme == EffectiveTheme::Dark {
        return;
    }
    match theme {
        EffectiveTheme::Dark => {}
        EffectiveTheme::NoColor => {
            for cell in &mut buf.content {
                let emphasize = is_highlight_bg(cell.bg);
                cell.set_fg(Color::Reset);
                cell.set_bg(Color::Reset);
                if emphasize {
                    cell.modifier.insert(Modifier::REVERSED);
                }
            }
        }
        EffectiveTheme::Light => {
            for cell in &mut buf.content {
                cell.set_fg(map_light(cell.fg, false));
                cell.set_bg(map_light(cell.bg, true));
            }
        }
        EffectiveTheme::HighContrast => {
            for cell in &mut buf.content {
                cell.set_fg(map_high_contrast(cell.fg, false));
                cell.set_bg(map_high_contrast(cell.bg, true));
            }
        }
        EffectiveTheme::Ansi => {
            for cell in &mut buf.content {
                cell.set_fg(map_ansi(cell.fg, false));
                cell.set_bg(map_ansi(cell.bg, true));
            }
        }
    }
}

fn is_highlight_bg(color: Color) -> bool {
    matches!(
        color,
        CURSOR_BG
            | TAB_ACTIVE_BG
            | SIDEBAR_FOCUSED_BG
            | EDITOR_SELECTION_BG
            | WARNING
            | PRIMARY
            | SUCCESS
            | ERROR
            | INFO
            | ACCENT
            | WARNING_MUTED
            | ERROR_MUTED
            | SCROLL_THUMB
            | SCROLL_THUMB_HOVER
            | SCROLL_THUMB_ACTIVE
    )
}

fn map_light(color: Color, is_bg: bool) -> Color {
    match color {
        SCREEN_BG | DIALOG_BG | SCROLL_TRACK_BG if is_bg => Color::Rgb(0xF7, 0xF7, 0xF5),
        SIDEBAR_BG if is_bg => Color::Rgb(0xEF, 0xEF, 0xEC),
        TOPBAR_BG | FOOTER_BG if is_bg => Color::Rgb(0xE8, 0xE5, 0xF0),
        BLOCK_BG | CURRENT_LINE_BG if is_bg => Color::Rgb(0xE9, 0xE9, 0xE6),
        CHAT_USER_BG if is_bg => Color::Rgb(0xEE, 0xEA, 0xF5),
        CHAT_CHIP_BG | ACTION_CHIP_BG if is_bg => Color::Rgb(0xE3, 0xDF, 0xEE),
        ACTION_CHIP_PRIMARY_BG if is_bg => Color::Rgb(0xDF, 0xD6, 0xF6),
        ACTION_CHIP_SUCCESS_BG if is_bg => Color::Rgb(0xD8, 0xF2, 0xE2),
        ACTION_CHIP_INFO_BG if is_bg => Color::Rgb(0xD6, 0xEC, 0xF8),
        ACTION_CHIP_WARNING_BG if is_bg => Color::Rgb(0xFA, 0xE8, 0xD2),
        ACTION_CHIP_DANGER_BG if is_bg => Color::Rgb(0xFA, 0xDC, 0xDF),
        TAB_ACTIVE_BG if is_bg => Color::Rgb(0xD8, 0xCE, 0xF2),
        HOVER_BG | OVERLAY_BG if is_bg => Color::Rgb(0xDF, 0xDF, 0xDC),
        SELECTION_INACTIVE_BG if is_bg => Color::Rgb(0xDC, 0xDC, 0xE4),
        SIDEBAR_FOCUSED_BG if is_bg => Color::Rgb(0xCF, 0xC8, 0xE6),
        EDITOR_SELECTION_BG if is_bg => Color::Rgb(0xC9, 0xC2, 0xEC),
        CURSOR_BG => Color::Rgb(0x5B, 0x45, 0xB8),
        CURSOR_FG | CHIP_FG => Color::Rgb(0xFF, 0xFF, 0xFF),
        FG | FOOTER_DESC => Color::Rgb(0x1E, 0x1E, 0x24),
        TAB_INACTIVE => Color::Rgb(0x4A, 0x4A, 0x55),
        MUTED => Color::Rgb(0x63, 0x63, 0x70),
        BORDER => Color::Rgb(0xA6, 0xA6, 0xB2),
        PRIMARY => Color::Rgb(0x65, 0x38, 0xC9),
        PRIMARY_MUTED => Color::Rgb(0x7B, 0x56, 0xBF),
        SECONDARY => Color::Rgb(0x4E, 0x4E, 0xA8),
        ACCENT => Color::Rgb(0xB8, 0x1D, 0x7A),
        SUCCESS => Color::Rgb(0x15, 0x7F, 0x3D),
        WARNING | WARNING_MUTED => Color::Rgb(0xB4, 0x53, 0x09),
        DRAFT_YELLOW => Color::Rgb(0x9A, 0x67, 0x00),
        ERROR | ERROR_MUTED => Color::Rgb(0xC6, 0x28, 0x28),
        INFO => Color::Rgb(0x03, 0x69, 0xA1),
        SYNTAX_STRING => Color::Rgb(0x8A, 0x4B, 0x08),
        SCROLL_THUMB => Color::Rgb(0xAE, 0xAE, 0xBA),
        SCROLL_THUMB_HOVER => Color::Rgb(0x88, 0x88, 0x98),
        SCROLL_THUMB_ACTIVE => Color::Rgb(0x68, 0x68, 0x78),
        Color::Rgb(0xC7, 0xAE, 0xFF) => Color::Rgb(0x65, 0x38, 0xC9),
        Color::Rgb(r, g, b) if is_bg && r < 0x30 && g < 0x30 && b < 0x30 => {
            Color::Rgb(0xEE, 0xEE, 0xEA)
        }
        other => other,
    }
}

fn map_high_contrast(color: Color, is_bg: bool) -> Color {
    match color {
        SCREEN_BG | DIALOG_BG | SIDEBAR_BG | SCROLL_TRACK_BG if is_bg => {
            Color::Rgb(0x00, 0x00, 0x00)
        }
        TOPBAR_BG | FOOTER_BG | BLOCK_BG | CURRENT_LINE_BG | CHAT_USER_BG if is_bg => {
            Color::Rgb(0x10, 0x10, 0x10)
        }
        FG | FOOTER_DESC | TAB_INACTIVE => Color::Rgb(0xFF, 0xFF, 0xFF),
        MUTED => Color::Rgb(0xCC, 0xCC, 0xCC),
        BORDER => Color::Rgb(0xA0, 0xA0, 0xA0),
        PRIMARY => Color::Rgb(0xD7, 0xAF, 0xFF),
        SUCCESS => Color::Rgb(0x5F, 0xFF, 0x5F),
        WARNING => Color::Rgb(0xFF, 0xD7, 0x00),
        ERROR => Color::Rgb(0xFF, 0x55, 0x55),
        INFO => Color::Rgb(0x5F, 0xFF, 0xFF),
        CURSOR_BG => Color::Rgb(0xFF, 0xFF, 0xFF),
        CURSOR_FG | CHIP_FG => Color::Rgb(0x00, 0x00, 0x00),
        other => other,
    }
}

fn map_ansi(color: Color, is_bg: bool) -> Color {
    match color {
        SCREEN_BG | DIALOG_BG | SIDEBAR_BG | SCROLL_TRACK_BG | BLOCK_BG | CHAT_USER_BG if is_bg => {
            Color::Reset
        }
        TOPBAR_BG
        | FOOTER_BG
        | CHAT_CHIP_BG
        | ACTION_CHIP_BG
        | HOVER_BG
        | OVERLAY_BG
        | CURRENT_LINE_BG
        | SELECTION_INACTIVE_BG
        | SIDEBAR_FOCUSED_BG
        | ACTION_CHIP_PRIMARY_BG
        | ACTION_CHIP_SUCCESS_BG
        | ACTION_CHIP_INFO_BG
        | ACTION_CHIP_WARNING_BG
        | ACTION_CHIP_DANGER_BG
            if is_bg =>
        {
            Color::Black
        }
        TAB_ACTIVE_BG | EDITOR_SELECTION_BG if is_bg => Color::DarkGray,
        CURSOR_BG => Color::Blue,
        CURSOR_FG | CHIP_FG => Color::Black,
        FG | FOOTER_DESC => Color::Reset,
        MUTED | BORDER | TAB_INACTIVE | SCROLL_THUMB | SCROLL_THUMB_HOVER | SCROLL_THUMB_ACTIVE => {
            Color::DarkGray
        }
        PRIMARY | PRIMARY_MUTED | SECONDARY | Color::Rgb(0xC7, 0xAE, 0xFF) => Color::Magenta,
        ACCENT => Color::LightMagenta,
        SUCCESS => Color::Green,
        WARNING | WARNING_MUTED | DRAFT_YELLOW | SYNTAX_STRING => Color::Yellow,
        ERROR | ERROR_MUTED => Color::Red,
        INFO => Color::Cyan,
        Color::Rgb(_, _, _) if is_bg => Color::Reset,
        Color::Rgb(_, _, _) => Color::Gray,
        other => other,
    }
}

/// Minimum vertical thumb length. Proportional geometry collapses to a single
/// row on very long content, which is hard to see and to grab.
const MIN_SCROLLBAR_THUMB: usize = 3;

/// Minimum horizontal thumb length, in cells. A horizontal bar spans more
/// cells than a vertical bar spans rows, so a proportional thumb still needs
/// room to read as a target.
const MIN_SCROLLBAR_THUMB_HORIZONTAL: usize = 4;

/// Axis a scrollbar runs along, which selects the extent it measures and paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollAxis {
    Vertical,
    Horizontal,
}

impl ScrollAxis {
    fn min_thumb(self) -> usize {
        match self {
            ScrollAxis::Vertical => MIN_SCROLLBAR_THUMB,
            ScrollAxis::Horizontal => MIN_SCROLLBAR_THUMB_HORIZONTAL,
        }
    }
}

/// Pointer state of a scrollbar, which selects the thumb fill; the track fill
/// never changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThumbState {
    Idle,
    Hovered,
    Grabbed,
}

/// Paints a scrollbar as solid cells, the way iCode's Textual bar paints
/// reverse-video blocks.
///
/// A vertical bar returns one line per row; a horizontal bar returns a single
/// line of `extent` half-height blocks, because it spans one row. The half
/// block keeps the horizontal bar visually thin while preserving the full-row
/// pointer target. Vertical thumb and track use a background fill; the
/// horizontal bar uses a foreground half block so the row's upper half stays
/// quiet. `state` lifts the thumb colour only.
/// Paints a solid scrollbar directly into `buf` with zero heap allocations.
pub(crate) fn paint_scrollbar(
    buf: &mut ratatui::buffer::Buffer,
    area: ratatui::layout::Rect,
    total: usize,
    start: usize,
    axis: ScrollAxis,
    state: ThumbState,
) {
    let extent = match axis {
        ScrollAxis::Vertical => area.height as usize,
        ScrollAxis::Horizontal => area.width as usize,
    };
    let Some((thumb_pos, thumb_len)) = scrollbar_thumb(total, extent, start, axis) else {
        return;
    };
    let thumb_color = match state {
        ThumbState::Idle => SCROLL_THUMB,
        ThumbState::Hovered => SCROLL_THUMB_HOVER,
        ThumbState::Grabbed => SCROLL_THUMB_ACTIVE,
    };
    let thumb_range = thumb_pos..thumb_pos + thumb_len;
    match axis {
        ScrollAxis::Vertical => {
            if area.width == 0 {
                return;
            }
            let x = area.x;
            for index in 0..extent {
                let bg = if thumb_range.contains(&index) {
                    thumb_color
                } else {
                    SCROLL_TRACK_BG
                };
                if let Some(cell) = buf.cell_mut((x, area.y + index as u16)) {
                    cell.set_symbol(" ");
                    cell.set_style(Style::default().bg(bg));
                }
            }
        }
        ScrollAxis::Horizontal => {
            if area.height == 0 {
                return;
            }
            let y = area.y;
            for index in 0..extent {
                let fg = if thumb_range.contains(&index) {
                    thumb_color
                } else {
                    SCROLL_TRACK_BG
                };
                if let Some(cell) = buf.cell_mut((area.x + index as u16, y)) {
                    cell.set_symbol("▄");
                    cell.set_style(Style::default().fg(fg));
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn scrollbar_lines(
    total: usize,
    extent: usize,
    start: usize,
    axis: ScrollAxis,
    state: ThumbState,
) -> Vec<Line<'static>> {
    let Some((thumb_pos, thumb_len)) = scrollbar_thumb(total, extent, start, axis) else {
        return Vec::new();
    };
    let thumb_color = match state {
        ThumbState::Idle => SCROLL_THUMB,
        ThumbState::Hovered => SCROLL_THUMB_HOVER,
        ThumbState::Grabbed => SCROLL_THUMB_ACTIVE,
    };
    let is_thumb = |index: usize| (thumb_pos..thumb_pos + thumb_len).contains(&index);
    match axis {
        ScrollAxis::Vertical => (0..extent)
            .map(|index| {
                let bg = if is_thumb(index) {
                    thumb_color
                } else {
                    SCROLL_TRACK_BG
                };
                Line::styled(" ", Style::default().bg(bg))
            })
            .collect(),
        ScrollAxis::Horizontal => {
            let spans = (0..extent)
                .map(|index| {
                    let fg = if is_thumb(index) {
                        thumb_color
                    } else {
                        SCROLL_TRACK_BG
                    };
                    Span::styled("▄", Style::default().fg(fg))
                })
                .collect::<Vec<_>>();
            vec![Line::from(spans)]
        }
    }
}

/// Thumb geometry for pointer hit-testing. Shares one implementation with the
/// drawn bar so a grab lands on the cells the user sees.
pub(crate) fn scrollbar_thumb(
    total: usize,
    extent: usize,
    start: usize,
    axis: ScrollAxis,
) -> Option<(usize, usize)> {
    scrollbar_geometry(total, extent, start, axis.min_thumb())
}

/// Resolves the thumb position and length for a viewport, or `None` when the
/// content fits and no bar is needed.
fn scrollbar_geometry(
    total: usize,
    height: usize,
    start: usize,
    min_thumb: usize,
) -> Option<(usize, usize)> {
    if height == 0 || total <= height {
        return None;
    }
    // Keep at least one track row visible when the viewport allows it, so a
    // short panel does not render a full-height thumb.
    let min_thumb = min_thumb.min(height.saturating_sub(1).max(1));
    let thumb_len = height
        .saturating_mul(height)
        .div_ceil(total)
        .max(min_thumb)
        .clamp(1, height);
    let track = height - thumb_len;
    let scrollable = total - height;
    let thumb_pos = start.min(scrollable).saturating_mul(track) / scrollable;
    Some((thumb_pos, thumb_len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn test_panel_chrome_and_selection() {
        for focused in [false, true] {
            let mut terminal = Terminal::new(TestBackend::new(12, 4)).unwrap();
            terminal
                .draw(|frame| frame.render_widget(panel_block("Title", focused), frame.area()))
                .unwrap();
            let corner = &terminal.backend().buffer()[(0, 0)];
            assert_eq!(corner.symbol(), "╭");
            assert_eq!(corner.fg, if focused { PRIMARY } else { BORDER });
            let style = selected_row(focused);
            assert_eq!(
                style.bg,
                Some(if focused {
                    CURSOR_BG
                } else {
                    SELECTION_INACTIVE_BG
                })
            );
            assert_eq!(style.fg, Some(if focused { CURSOR_FG } else { FG }));
        }
    }

    #[test]
    fn scrollbar_bounds_clamp_and_hide_when_content_fits() {
        assert!(scrollbar_lines(10, 0, 0, ScrollAxis::Vertical, ThumbState::Idle).is_empty());
        assert!(scrollbar_lines(4, 4, 0, ScrollAxis::Vertical, ThumbState::Idle).is_empty());
        assert_eq!(
            scrollbar_lines(10, 4, usize::MAX, ScrollAxis::Vertical, ThumbState::Idle),
            scrollbar_lines(10, 4, 6, ScrollAxis::Vertical, ThumbState::Idle)
        );
        assert_eq!(
            scrollbar_lines(10, 4, 0, ScrollAxis::Vertical, ThumbState::Idle)[0]
                .style
                .bg,
            Some(SCROLL_THUMB)
        );
        assert_eq!(
            scrollbar_lines(10, 4, 6, ScrollAxis::Vertical, ThumbState::Idle)[3]
                .style
                .bg,
            Some(SCROLL_THUMB)
        );
    }

    fn thumb_cells(lines: &[Line<'static>]) -> usize {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .filter(|span| {
                        span.style.bg.or(line.style.bg) == Some(SCROLL_THUMB)
                            || span.style.fg == Some(SCROLL_THUMB)
                    })
                    .count()
            })
            .sum()
    }

    #[test]
    fn vertical_scrollbar_keeps_a_grabbable_thumb() {
        assert_eq!(
            thumb_cells(&scrollbar_lines(
                1000,
                20,
                0,
                ScrollAxis::Vertical,
                ThumbState::Idle
            )),
            MIN_SCROLLBAR_THUMB
        );
        let lengths = [40, 200, 2000].map(|total| {
            thumb_cells(&scrollbar_lines(
                total,
                20,
                0,
                ScrollAxis::Vertical,
                ThumbState::Idle,
            ))
        });
        assert!(lengths[0] >= lengths[1] && lengths[1] >= lengths[2]);
        assert!(lengths[2] >= MIN_SCROLLBAR_THUMB);
        // Tiny viewports still leave one track row instead of a full thumb.
        assert_eq!(
            thumb_cells(&scrollbar_lines(
                1000,
                2,
                0,
                ScrollAxis::Vertical,
                ThumbState::Idle
            )),
            1
        );
    }

    #[test]
    fn vertical_scrollbar_thumb_sticks_to_both_ends() {
        let top = scrollbar_lines(1000, 20, 0, ScrollAxis::Vertical, ThumbState::Idle);
        assert_eq!(top[0].style.bg, Some(SCROLL_THUMB));
        let bottom = scrollbar_lines(1000, 20, 980, ScrollAxis::Vertical, ThumbState::Idle);
        assert_eq!(bottom[0].style.bg, Some(SCROLL_TRACK_BG));
        assert_eq!(bottom[19].style.bg, Some(SCROLL_THUMB));
    }

    #[test]
    fn horizontal_scrollbar_paints_one_row_of_thin_half_blocks() {
        let lines = scrollbar_lines(1000, 20, 0, ScrollAxis::Horizontal, ThumbState::Idle);
        assert_eq!(lines.len(), 1, "a horizontal bar spans one row");
        assert_eq!(lines[0].width(), 20);
        assert_eq!(lines[0].spans[0].content, "▄");
        assert_eq!(
            lines[0].spans[0].style.bg, None,
            "half block, not a solid fill"
        );
        assert_eq!(
            lines[0]
                .spans
                .iter()
                .filter(|span| span.style.fg == Some(SCROLL_THUMB))
                .count(),
            MIN_SCROLLBAR_THUMB_HORIZONTAL
        );
        assert_eq!(lines[0].spans[0].style.fg, Some(SCROLL_THUMB));
    }

    #[test]
    fn scrollbar_paints_solid_cells_with_pointer_state() {
        let lines = scrollbar_lines(1000, 20, 0, ScrollAxis::Vertical, ThumbState::Idle);
        assert_eq!(lines.len(), 20);
        assert_eq!(lines[0].spans[0].content, " ");
        assert_eq!(lines[0].style.bg, Some(SCROLL_THUMB));
        assert_eq!(lines[19].style.bg, Some(SCROLL_TRACK_BG));

        // Only the thumb answers the pointer; the track stays quiet.
        let hovered = scrollbar_lines(1000, 20, 0, ScrollAxis::Vertical, ThumbState::Hovered);
        assert_eq!(hovered[0].style.bg, Some(SCROLL_THUMB_HOVER));
        assert_eq!(hovered[19].style.bg, Some(SCROLL_TRACK_BG));
        let grabbed = scrollbar_lines(1000, 20, 0, ScrollAxis::Vertical, ThumbState::Grabbed);
        assert_eq!(grabbed[0].style.bg, Some(SCROLL_THUMB_ACTIVE));

        let horizontal = scrollbar_lines(1000, 20, 0, ScrollAxis::Horizontal, ThumbState::Grabbed);
        assert_eq!(horizontal[0].spans[0].style.fg, Some(SCROLL_THUMB_ACTIVE));
        assert_eq!(horizontal[0].spans[0].style.bg, None);
    }

    #[test]
    fn both_axes_share_the_border_bar_geometry() {
        assert!(scrollbar_lines(4, 4, 0, ScrollAxis::Horizontal, ThumbState::Idle).is_empty());
        assert!(scrollbar_lines(10, 0, 0, ScrollAxis::Horizontal, ThumbState::Idle).is_empty());
        let lines = scrollbar_lines(1000, 20, 0, ScrollAxis::Vertical, ThumbState::Idle);
        assert_eq!(thumb_cells(&lines), MIN_SCROLLBAR_THUMB);
        let horizontal = scrollbar_lines(1000, 20, 0, ScrollAxis::Horizontal, ThumbState::Idle);
        assert_eq!(thumb_cells(&horizontal), MIN_SCROLLBAR_THUMB_HORIZONTAL);
    }

    #[test]
    fn test_footer_preserves_text_and_styles_only_key_as_primary() {
        let line = footer_line([Span::raw(" Save [Ctrl+s] ")]);
        assert_eq!(line.to_string(), " Save [Ctrl+s] ");
        assert_eq!(line.style.bg, Some(FOOTER_BG));
        let key = line
            .spans
            .iter()
            .find(|span| span.content == "[Ctrl+s]")
            .unwrap();
        assert_eq!(key.style.fg, Some(PRIMARY));
        assert!(key.style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(line.spans[0].style.fg, Some(FOOTER_DESC));
    }

    #[test]
    fn test_popup_selection_fills_metadata_and_trailing_cells() {
        let lines = popup_rows(
            vec![Line::from(vec![
                Span::styled("Selected", selected_row(true)),
                Span::styled(" meta", muted()),
            ])],
            20,
        );
        assert_eq!(lines[0].width(), 20);
        assert!(
            lines[0]
                .spans
                .iter()
                .all(|span| span.style.bg == Some(CURSOR_BG) && span.style.fg == Some(CURSOR_FG))
        );
    }

    #[test]
    fn test_page_color_budget() {
        const CAPS: &[(&str, &str, usize)] = &[
            ("ui.rs", include_str!("ui.rs"), 0),
            ("highlight.rs", include_str!("highlight.rs"), 0),
            ("mindmap.rs", include_str!("mindmap.rs"), 0),
            ("authoring_tab.rs", include_str!("authoring_tab.rs"), 0),
            ("test_points_tab.rs", include_str!("test_points_tab.rs"), 0),
            ("ui/chat.rs", include_str!("ui/chat.rs"), 0),
            ("ui/help.rs", include_str!("ui/help.rs"), 0),
            ("markdown.rs", include_str!("markdown.rs"), 0),
        ];
        for &(path, source, cap) in CAPS {
            let count = source.matches("Color::").count();
            assert!(count <= cap, "{path}: {count} raw colors exceeds cap {cap}");
        }
    }
}
