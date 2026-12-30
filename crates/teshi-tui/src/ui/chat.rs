//! AI chat rendering shared by the AI tab and the MindMap side panel.
//!
//! Chat history is wrapped here rather than by `Paragraph`, so every wrapped
//! row can carry the message's colored left rail and block backgrounds can be
//! padded to the full row width.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use teshi_agent::pipeline::GenerationStage;
use teshi_core::llm::ToolCall;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{
    AiChatMessage, AiRole, AiStatus, App, ChangeKind, ChatAnchor, ChatSelection, ClickableRegion,
};
use crate::markdown::render_markdown_width;
use crate::theme;

/// Left rail drawn on every row of a user or assistant message.
const RAIL: &str = "▌ ";
/// Guide for thinking, tool details and replies that have not finished; the same two-cell
/// source offset.
const QUIET_RAIL: &str = "▎ ";
/// Secondary vertical guide drawn beneath `▾` for expanded thinking and tool blocks,
/// aligning body text with the header label just like iCode's nested fold guides.
const INNER_GUIDE: &str = "│ ";
/// Indent from the guide to a tool result's text, keeping it a step inside the call row.
const TOOL_RESULT_INDENT: &str = "  ";
/// Fallback cursor glyph appended to a streaming response.
const STREAM_CURSOR: &str = "▌";

/// Where the chat panel is drawn; selects greeting length and optional extras.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChatPlacement {
    /// Full-size panel in the AI tab, with slash-command suggestions.
    Tab,
    /// Compact panel embedded in the MindMap tab.
    Embedded,
}

#[derive(Clone)]
struct ChatSourceRange {
    block: usize,
    start: usize,
    end: usize,
    display_start: usize,
    display_end: usize,
}

#[derive(Clone)]
struct ChatProjectedLine {
    line: Line<'static>,
    source: Option<ChatSourceRange>,
    action: Option<crate::keymap::Action>,
    /// Optional fold-toggle action bound only to the 2-cell inner vertical guide
    /// (`│ `) of an expanded thinking or tool block, keeping body text selectable.
    guide_action: Option<crate::keymap::Action>,
    image: Option<ImageRow>,
}

/// One row of a cell box reserved for an attached image.
#[derive(Clone)]
struct ImageRow {
    path: std::rc::Rc<std::path::PathBuf>,
    /// Row within the box, from 0.
    row: u16,
    /// Box size in cells.
    size: (u16, u16),
}

/// Tallest image box in the transcript, in rows.
const IMAGE_BOX_MAX_ROWS: u16 = 16;

/// Cell box for an image of `pixels`, fitted within `max_cols` x
/// [`IMAGE_BOX_MAX_ROWS`] with its aspect ratio kept.
///
/// The box comes from the file header, not the decoded image, so the layout
/// is final before the pixels arrive. Small images keep their native size:
/// enlarging a screenshot only blurs it.
fn image_box(
    (width, height): (u32, u32),
    (font_w, font_h): (u16, u16),
    max_cols: u16,
) -> (u16, u16) {
    if width == 0 || height == 0 || max_cols == 0 {
        return (0, 0);
    }
    let (font_w, font_h) = (f64::from(font_w.max(1)), f64::from(font_h.max(1)));
    let (width, height) = (f64::from(width), f64::from(height));
    let scale = (f64::from(max_cols) * font_w / width)
        .min(f64::from(IMAGE_BOX_MAX_ROWS) * font_h / height)
        .min(1.0);
    let cells =
        |pixels: f64, font: f64, max: u16| ((pixels * scale / font).ceil() as u16).clamp(1, max);
    (
        cells(width, font_w, max_cols),
        cells(height, font_h, IMAGE_BOX_MAX_ROWS),
    )
}

#[derive(Clone)]
struct ChatBlock {
    key: usize,
    text: std::rc::Rc<String>,
}

#[derive(Clone)]
struct UserMessageAnchor {
    line_index: usize,
    preview: String,
    timestamp: Option<String>,
}

/// Owned chunk of projected lines and selectable blocks for a single cached
/// message or activity group.
#[derive(Clone)]
struct ChatChunkProjection {
    lines: Vec<std::rc::Rc<ChatProjectedLine>>,
    blocks: Vec<ChatBlock>,
}

/// Zero-copy segmented view over historical + streaming projected lines.
///
/// Reuses `history` and finalized `partial_stable` vectors via `Rc::clone`
/// so streaming tokens never clone thousands of historical `Rc<ChatProjectedLine>`
/// entries or re-scan them for rail bridging.
#[derive(Clone)]
struct ProjectedLineVec {
    history: std::rc::Rc<Vec<std::rc::Rc<ChatProjectedLine>>>,
    bridged_history_blanks: usize,
    bridge_line: std::rc::Rc<ChatProjectedLine>,
    tail_pre: Vec<std::rc::Rc<ChatProjectedLine>>,
    partial_stable: Option<std::rc::Rc<Vec<std::rc::Rc<ChatProjectedLine>>>>,
    tail_post: Vec<std::rc::Rc<ChatProjectedLine>>,
}

impl ProjectedLineVec {
    fn len(&self) -> usize {
        self.history.len()
            + self.tail_pre.len()
            + self.partial_stable.as_ref().map_or(0, |v| v.len())
            + self.tail_post.len()
    }

    #[allow(dead_code)]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn get(&self, index: usize) -> Option<&std::rc::Rc<ChatProjectedLine>> {
        let h_len = self.history.len();
        if index < h_len {
            if self.bridged_history_blanks > 0
                && index >= h_len.saturating_sub(self.bridged_history_blanks)
            {
                return Some(&self.bridge_line);
            }
            return self.history.get(index);
        }
        let idx = index - h_len;
        let pre_len = self.tail_pre.len();
        if idx < pre_len {
            return self.tail_pre.get(idx);
        }
        let idx = idx - pre_len;
        let stable_len = self.partial_stable.as_ref().map_or(0, |v| v.len());
        if idx < stable_len {
            return self.partial_stable.as_ref().and_then(|v| v.get(idx));
        }
        self.tail_post.get(idx - stable_len)
    }

    #[cfg(test)]
    fn iter(&self) -> ProjectedLineIter<'_> {
        ProjectedLineIter {
            vec: self,
            front: 0,
            back: self.len(),
        }
    }
}

impl std::ops::Index<usize> for ProjectedLineVec {
    type Output = std::rc::Rc<ChatProjectedLine>;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index).expect("projected line index out of bounds")
    }
}

#[cfg(test)]
struct ProjectedLineIter<'a> {
    vec: &'a ProjectedLineVec,
    front: usize,
    back: usize,
}

#[cfg(test)]
impl<'a> Iterator for ProjectedLineIter<'a> {
    type Item = &'a std::rc::Rc<ChatProjectedLine>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        let item = self.vec.get(self.front);
        self.front += 1;
        item
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let rem = self.back.saturating_sub(self.front);
        (rem, Some(rem))
    }
}

#[cfg(test)]
impl DoubleEndedIterator for ProjectedLineIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        self.back -= 1;
        self.vec.get(self.back)
    }
}

#[cfg(test)]
impl ExactSizeIterator for ProjectedLineIter<'_> {}

#[derive(Clone)]
struct ChatBlockList {
    history: std::rc::Rc<Vec<ChatBlock>>,
    tail: Vec<ChatBlock>,
}

impl ChatBlockList {
    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = &ChatBlock> {
        self.history.iter().chain(self.tail.iter())
    }

    fn get(&self, index: usize) -> Option<&ChatBlock> {
        let h_len = self.history.len();
        if index < h_len {
            self.history.get(index)
        } else {
            self.tail.get(index - h_len)
        }
    }

    fn find(&self, key: usize) -> Option<&ChatBlock> {
        self.tail
            .iter()
            .find(|b| b.key == key)
            .or_else(|| self.history.iter().find(|b| b.key == key))
    }

    fn position(&self, key: usize) -> Option<usize> {
        if let Some(pos) = self.history.iter().position(|b| b.key == key) {
            return Some(pos);
        }
        self.tail
            .iter()
            .position(|b| b.key == key)
            .map(|pos| self.history.len() + pos)
    }
}

#[derive(Clone)]
struct ChatProjection {
    lines: ProjectedLineVec,
    blocks: ChatBlockList,
    user_anchors: std::rc::Rc<Vec<UserMessageAnchor>>,
}

type CachedActivity = (
    Vec<(
        String,
        Option<String>,
        Option<teshi_agent::backend::ToolActivityInfo>,
    )>,
    bool,
    bool,
    String,
    ChatChunkProjection,
);

struct CachedMessageEntry {
    message: AiChatMessage,
    expanded: bool,
    show_reasoning: bool,
    completed: bool,
    tool_outcomes: Vec<bool>,
    projection: ChatChunkProjection,
}

fn tool_calls_equal(left: Option<&Vec<ToolCall>>, right: Option<&Vec<ToolCall>>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(x, y)| {
                    x.id == y.id
                        && x.name == y.name
                        && x.arguments == y.arguments
                        && x.execution_duration_ms == y.execution_duration_ms
                })
        }
        _ => false,
    }
}

struct CachedHistory {
    key: u64,
    lines: std::rc::Rc<Vec<std::rc::Rc<ChatProjectedLine>>>,
    blocks: std::rc::Rc<Vec<ChatBlock>>,
    user_anchors: std::rc::Rc<Vec<UserMessageAnchor>>,
    active_turn_start: Option<usize>,
    active_turn_folded: bool,
    latest_turn_folded: bool,
    active_header_emitted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PartialStreamMode {
    /// `stable_bytes` ends at a top-level Markdown block boundary.
    #[default]
    TopLevel,
    /// `stable_bytes` sits immediately after a `\n`-terminated line inside an
    /// open fenced code block `(fence_byte, fence_len)`.
    OpenFence(u8, usize),
    /// `stable_bytes` sits at a word-wrap boundary inside a plain-text single
    /// paragraph containing no Markdown formatting delimiters.
    PlainParagraph,
}

struct CachedPartial {
    agent_id: usize,
    width: usize,
    /// Streaming boundary mode at `stable_bytes`.
    mode: PartialStreamMode,
    /// Byte offset in `partial` up to the last finalized boundary.
    stable_bytes: usize,
    /// Fingerprint of `&partial[..stable_bytes]` to verify append-only growth.
    stable_sample_hash: u64,
    /// Finalized railed/source-mapped rows for `&partial[..stable_bytes]` (including role header).
    stable_lines: std::rc::Rc<Vec<std::rc::Rc<ChatProjectedLine>>>,
    /// Accumulated plain text for `&partial[..stable_bytes]`.
    stable_plain: String,
    /// Character count of `stable_plain`.
    stable_plain_chars: usize,
    /// Full cached length & sample hash for exact-hit fast path.
    full_len: usize,
    full_hash: u64,
    waiting: bool,
    /// Live suffix rows (after `stable_lines`) + trailing blank line.
    suffix_lines: Vec<std::rc::Rc<ChatProjectedLine>>,
    block: ChatBlock,
}

#[derive(Default, PartialEq, Eq)]
struct ChatLayoutContext {
    agent_id: usize,
    width: usize,
    activity_details_expanded: bool,
    has_pixels: bool,
    font_size: Option<(u16, u16)>,
    root_dir: std::path::PathBuf,
    today: Option<chrono::NaiveDate>,
}

/// Cached immutable message layouts, shared by drawing and pointer projection.
#[derive(Default)]
pub(crate) struct ChatLayoutCache {
    context: ChatLayoutContext,
    activities: std::collections::HashMap<usize, CachedActivity>,
    entries: std::collections::HashMap<usize, CachedMessageEntry>,
    history: Option<CachedHistory>,
    partial: Option<CachedPartial>,
    full: Option<(u64, std::rc::Rc<ChatProjection>)>,
}

/// Returns today's local date, cached per thread for 30 seconds to avoid
/// per-frame `localtime_r` / timezone syscalls in hot scroll paths.
fn cached_today() -> chrono::NaiveDate {
    use std::cell::Cell;
    use std::time::{Duration, Instant};
    thread_local! {
        static TODAY_CACHE: Cell<Option<(Instant, chrono::NaiveDate)>> = const { Cell::new(None) };
    }
    let now = Instant::now();
    TODAY_CACHE.with(|cell| {
        if let Some((at, date)) = cell.get()
            && now.duration_since(at) < Duration::from_secs(30)
        {
            return date;
        }
        let date = chrono::Local::now().date_naive();
        cell.set(Some((now, date)));
        date
    })
}

/// A transcript timestamp can change from a time to a date at local midnight.
pub(crate) fn transcript_date_changed(app: &App) -> bool {
    app.chat_history_rect.is_some()
        && app
            .chat_layout_cache
            .borrow()
            .context
            .today
            .is_some_and(|date| date != cached_today())
}

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn borrow_line<'a>(line: &'a Line<'static>) -> Line<'a> {
    let spans: Vec<Span<'a>> = line
        .spans
        .iter()
        .map(|s| Span::styled(s.content.as_ref(), s.style))
        .collect();
    let mut out = Line::from(spans).style(line.style);
    out.alignment = line.alignment;
    out
}

fn to_static_line(line: Line<'_>) -> Line<'static> {
    let spans: Vec<Span<'static>> = line
        .spans
        .into_iter()
        .map(|s| Span::styled(s.content.into_owned(), s.style))
        .collect();
    let mut out = Line::from(spans).style(line.style);
    out.alignment = line.alignment;
    out
}

fn fingerprint(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn plain_markdown_text(text: &str) -> String {
    render_markdown_width(text, 0)
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Width-aware variant of [`plain_markdown_text`]: width-sensitive
/// decorations (table compression, horizontal rules) target `decor_width`
/// instead of staying natural-width, so wrapped table rows on screen remain
/// byte-identical to the block text and stay selectable.
fn plain_markdown_text_at(text: &str, decor_width: u16) -> String {
    crate::markdown::render_markdown_selection(text, decor_width)
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Extracts plain text directly from already-rendered markdown lines (with
/// width padding stripped from right-padded code/quote rows) to avoid parsing
/// the same markdown buffer twice during streaming.
fn rendered_markdown_plain_text(lines: &[Line<'_>]) -> String {
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let raw = line_text(line);
        let trimmed =
            if line.style.bg.is_some() || line.spans.last().is_some_and(|s| s.style.bg.is_some()) {
                raw.trim_end_matches(' ')
            } else {
                raw.as_str()
            };
        out.push_str(trimmed);
    }
    out
}

fn starts_with_list_marker_raw(line: &str) -> bool {
    if line.starts_with("- ")
        || line.starts_with("* ")
        || line.starts_with("+ ")
        || line == "-"
        || line == "*"
        || line == "+"
    {
        return true;
    }
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    i > 0 && i + 1 < bytes.len() && (bytes[i] == b'.' || bytes[i] == b')') && bytes[i + 1] == b' '
}

/// Finds the largest byte offset `>= from` in `text` that sits at a safe
/// top-level Markdown block boundary where everything in `&text[..split]` is
/// guaranteed immutable regardless of subsequent appended tokens.
///
/// Assumes `from` itself is outside any fenced code block or `<think>` tag.
fn find_safe_markdown_split(text: &str, from: usize) -> usize {
    if from >= text.len() || text.contains("<think>") || text.contains("</think>") {
        return from;
    }
    let slice = &text[from..];
    let mut offset = from;
    let mut in_fence: Option<(u8, usize)> = None;
    let mut saw_content = false;
    let mut saw_blank = false;
    let mut best_split = from;

    for raw_line in slice.split_inclusive('\n') {
        let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim_start();

        if let Some((fence_byte, fence_len)) = in_fence {
            let count = trimmed.bytes().take_while(|&b| b == fence_byte).count();
            if count >= fence_len && trimmed[count..].trim().is_empty() {
                in_fence = None;
            }
            saw_content = true;
            saw_blank = false;
            offset += raw_line.len();
            continue;
        }

        if trimmed.is_empty() {
            if saw_content {
                saw_blank = true;
            }
            offset += raw_line.len();
            continue;
        }

        // If a blank line preceded this line and this line starts a brand-new
        // unindented non-continuation top-level block, everything before this
        // line is a finalized Markdown block sequence.
        if saw_blank
            && !line.starts_with(' ')
            && !line.starts_with('\t')
            && !line.starts_with('>')
            && !line.starts_with('|')
            && !starts_with_list_marker_raw(line)
        {
            best_split = offset;
        }
        saw_content = true;
        saw_blank = false;

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence_byte = trimmed.as_bytes()[0];
            let fence_len = trimmed.bytes().take_while(|&b| b == fence_byte).count();
            if fence_len >= 3 {
                in_fence = Some((fence_byte, fence_len));
            }
        }
        offset += raw_line.len();
    }
    best_split
}

/// Returns true if `line` opens or closes a box-drawing diagram that requires
/// full-block width alignment in `markdown.rs`.
fn is_box_diagram_line(line: &str) -> bool {
    let trimmed = line.trim();
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let Some(last) = chars.next_back() else {
        return false;
    };
    matches!(first, '┌' | '├' | '└' | '│' | '╭' | '╰')
        && matches!(last, '┐' | '┤' | '┘' | '│' | '╮' | '╯')
}

/// Builds one styled code-block surface line matching `markdown::try_fenced_code_block`.
fn markdown_code_surface_line(spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let surface = Style::default().bg(theme::BLOCK_BG);
    let mut line = Line::from(spans).style(surface);
    let current = line.width();
    if width > current {
        line.spans
            .push(Span::styled(theme::spaces_cow(width - current), surface));
    }
    line
}

/// Returns true when `s` is plain single-line text with no Markdown inline or
/// block formatting characters, so greedy word-wrap prefixes are immutable.
fn is_plain_streaming_paragraph(s: &str, at_block_start: bool) -> bool {
    if s.is_empty() {
        return false;
    }
    if s.bytes().any(|b| {
        matches!(
            b,
            b'\n' | b'\r' | b'*' | b'_' | b'`' | b'[' | b']' | b'~' | b'<' | b'>' | b'\\' | b'|'
        )
    }) {
        return false;
    }
    if at_block_start {
        let trimmed = s.trim_start();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with('-')
            || trimmed.starts_with('+')
            || trimmed.starts_with('=')
            || trimmed.as_bytes().first().is_some_and(u8::is_ascii_digit)
        {
            return false;
        }
    }
    true
}

/// Splits plain single-line ASCII/Unicode text into finalized wrapped prefix
/// rows (leaving at least the final live wrapped row in the suffix) using the
/// same greedy word-wrap rule as `wrap_line_to_width`.
fn split_plain_wrapped_prefix(text: &str, width: usize) -> Option<(usize, Vec<String>)> {
    if width == 0 || !text.is_ascii() || text.len() <= width.saturating_mul(2) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut rows: Vec<String> = Vec::new();
    let mut row_start = 0usize;
    let mut pos = 0usize;
    let mut row_width = 0usize;
    let mut break_at: Option<usize> = None;

    while pos < bytes.len() {
        let b = bytes[pos];
        let is_ws = b.is_ascii_whitespace();
        if is_ws && row_width + 1 > width {
            rows.push(text[row_start..=pos].to_owned());
            pos += 1;
            row_start = pos;
            row_width = 0;
            break_at = None;
            continue;
        }
        if row_width + 1 > width && row_width > 0 {
            if let Some(split) = break_at {
                rows.push(text[row_start..split].to_owned());
                row_start = split;
                row_width = pos - split;
                break_at = None;
            } else {
                rows.push(text[row_start..pos].to_owned());
                row_start = pos;
                row_width = 0;
                break_at = None;
            }
        }
        row_width += 1;
        pos += 1;
        if is_ws {
            break_at = Some(pos);
        }
    }
    if rows.is_empty() || row_start == 0 {
        return None;
    }
    Some((row_start, rows))
}

fn find_char_slice(haystack: &[char], needle: &[char], from: usize) -> Option<(usize, usize)> {
    if needle.is_empty() || from > haystack.len() || needle.len() > haystack.len() {
        return None;
    }
    let last = haystack.len().saturating_sub(needle.len());
    (from..=last).find_map(|start| {
        (haystack[start..start + needle.len()] == *needle).then_some((start, start + needle.len()))
    })
}

fn find_display_source(
    block_text: &[char],
    display_text: &str,
    source_cursor: usize,
    display_start: usize,
) -> Option<(usize, usize, usize)> {
    let display_chars: Vec<char> = display_text.chars().collect();
    if let Some((start, end)) = find_char_slice(block_text, &display_chars, source_cursor) {
        return Some((start, end, display_start));
    }
    let has_display_prefix = display_chars
        .first()
        .is_some_and(|character| character.is_whitespace())
        || display_text.starts_with("Done")
        || display_text.starts_with("Failed")
        || display_text.starts_with("Running")
        || display_text.starts_with("Pending")
        || display_text.starts_with("Unconfirmed")
        || display_text.starts_with('✓')
        || display_text.starts_with('✗')
        || display_text.starts_with('○')
        || display_text.starts_with('▸')
        || display_text.starts_with('▾');
    if !has_display_prefix {
        return None;
    }
    // Fast path: strip leading whitespace directly (e.g. code-block indentation).
    if let Some(ws_end) = display_chars.iter().position(|ch| !ch.is_whitespace())
        && ws_end > 0
        && let Some((start, end)) =
            find_char_slice(block_text, &display_chars[ws_end..], source_cursor)
    {
        return Some((start, end, display_start + ws_end));
    }
    // Status badges and icon prefixes are short; bounding the scan prevents
    // quadratic blowups on wrapped/realigned rows that do not match verbatim.
    let max_prefix = display_chars.len().min(24);
    for prefix in 1..max_prefix {
        if let Some((start, end)) =
            find_char_slice(block_text, &display_chars[prefix..], source_cursor)
        {
            return Some((start, end, display_start + prefix));
        }
    }
    None
}

fn append_unselectable(out: &mut Vec<std::rc::Rc<ChatProjectedLine>>, lines: Vec<Line<'static>>) {
    out.extend(lines.into_iter().map(|line| {
        std::rc::Rc::new(ChatProjectedLine {
            line,
            source: None,
            action: None,
            guide_action: None,
            image: None,
        })
    }));
}

/// User turns and assistant replies show inline images; tool and thought
/// cards keep their text as-is.
fn shows_transcript_images(msg: &AiChatMessage) -> bool {
    match msg.role {
        AiRole::User => true,
        AiRole::Assistant => matches!(msg.source.as_deref(), None | Some("agent_progress")),
        AiRole::Tool => false,
    }
}

fn wrap_styled_spans(spans: Vec<Span<'static>>, max_width: usize) -> Vec<Line<'static>> {
    if max_width == 0 {
        return Vec::new();
    }
    let total: usize = spans.iter().map(|span| span.content.width()).sum();
    if total <= max_width {
        return vec![Line::from(spans)];
    }
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut current: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;
    for span in spans {
        let style = span.style;
        let mut piece = String::new();
        for ch in span.content.chars() {
            let w = ch.width().unwrap_or(0);
            if used + w > max_width && used > 0 {
                if !piece.is_empty() {
                    current.push(Span::styled(std::mem::take(&mut piece), style));
                }
                lines.push(Line::from(std::mem::take(&mut current)));
                used = 0;
            }
            piece.push(ch);
            used += w;
        }
        if !piece.is_empty() {
            current.push(Span::styled(piece, style));
        }
    }
    if !current.is_empty() {
        lines.push(Line::from(current));
    }
    lines
}

fn image_label_lines(
    tag: &str,
    path_display: &str,
    dims: Option<(u32, u32)>,
    exists: bool,
    role: AiRole,
    max_width: usize,
) -> Vec<Line<'static>> {
    let accent = if !exists {
        theme::WARNING
    } else if role == AiRole::User {
        theme::ACCENT
    } else {
        theme::PRIMARY
    };
    let mut spans = vec![
        Span::styled("▣  ", fg(accent)),
        Span::styled(tag.to_owned(), fg(accent).add_modifier(Modifier::BOLD)),
    ];
    if exists {
        spans.push(Span::styled(format!("  {path_display}"), muted()));
        if let Some((w, h)) = dims {
            spans.push(Span::styled(format!(" · {w}×{h}"), muted()));
        }
    } else {
        spans.push(Span::styled(
            format!("  {path_display} · file not found"),
            fg(theme::WARNING),
        ));
    }
    wrap_styled_spans(spans, max_width)
}

fn style_image_placeholders(lines: Vec<Line<'static>>, role: AiRole) -> Vec<Line<'static>> {
    let accent = match role {
        AiRole::User => theme::ACCENT,
        _ => theme::PRIMARY,
    };
    let chip_patch = Style::default().fg(accent).add_modifier(Modifier::BOLD);
    lines
        .into_iter()
        .map(|line| {
            let line_style = line.style;
            let mut spans = Vec::with_capacity(line.spans.len());
            for span in line.spans {
                let is_code =
                    span.style.bg == Some(theme::BLOCK_BG) || span.style.fg == Some(theme::WARNING);
                if is_code {
                    spans.push(span);
                    continue;
                }
                let ranges = crate::chat_images::placeholders(span.content.as_ref());
                if ranges.is_empty() {
                    spans.push(span);
                    continue;
                }
                let text = span.content.into_owned();
                let mut cursor = 0usize;
                for (range, _) in ranges {
                    if range.start > cursor {
                        spans.push(Span::styled(
                            text[cursor..range.start].to_owned(),
                            span.style,
                        ));
                    }
                    spans.push(Span::styled(
                        text[range.clone()].to_owned(),
                        span.style.patch(chip_patch),
                    ));
                    cursor = range.end;
                }
                if cursor < text.len() {
                    spans.push(Span::styled(text[cursor..].to_owned(), span.style));
                }
            }
            Line::from(spans).style(line_style)
        })
        .collect()
}

/// Appends a label row per image mentioned in a transcript message, plus a
/// box of rows for its pixels when the terminal can draw them.
///
/// Clicking the label or the box opens the full-screen viewer, which also
/// explains a missing pixel protocol and offers the system viewer.
fn append_message_images(
    out: &mut Vec<std::rc::Rc<ChatProjectedLine>>,
    app: &App,
    content: &str,
    width: usize,
    role: AiRole,
) {
    let mode = match role {
        AiRole::User => crate::chat_images::TranscriptImageMode::User,
        _ => crate::chat_images::TranscriptImageMode::Assistant,
    };
    let mentions = crate::chat_images::transcript_images(content, &app.project.root_dir, mode);
    let body = rail_body_width(width);
    let font = app.inline_images.font_size();
    let user_bg = Style::default().bg(theme::CHAT_USER_BG);
    let rail = match role {
        AiRole::User => RailKind::User,
        _ => RailKind::Guide,
    };
    for (index, mention) in mentions.into_iter().enumerate() {
        let abs_path = crate::chat_images::absolute_path(&mention.path);
        let exists = abs_path.is_file();
        let path_display = abs_path.display().to_string();
        let tag = crate::chat_images::placeholder(index + 1);
        let dims = exists
            .then(|| image::image_dimensions(&abs_path).ok())
            .flatten();
        let placeholder_style = (role == AiRole::User).then_some(user_bg);
        let label_lines: Vec<Line<'static>> =
            image_label_lines(&tag, &path_display, dims, exists, role, body as usize)
                .into_iter()
                .map(|line| match placeholder_style {
                    Some(style) => line.style(style),
                    None => line,
                })
                .collect();
        let size = match (dims, font) {
            (Some(pixels), Some(font)) => image_box(pixels, font, body),
            _ => (0, 0),
        };
        let box_rows = if size.0 > 0 { size.1 } else { 0 };
        let box_row_count = usize::from(box_rows);
        let mut spacer = Vec::new();
        let spacer_line = match placeholder_style {
            Some(style) => Line::default().style(style),
            None => Line::default(),
        };
        push_railed(&mut spacer, vec![spacer_line], rail, width);
        out.extend(spacer.into_iter().map(|line| {
            std::rc::Rc::new(ChatProjectedLine {
                line,
                source: None,
                action: None,
                guide_action: None,
                image: None,
            })
        }));
        let mut lines = Vec::new();
        push_railed(
            &mut lines,
            (0..box_rows)
                .map(|_| {
                    let line = Line::default();
                    match placeholder_style {
                        Some(style) => line.style(style),
                        None => line,
                    }
                })
                .chain(label_lines)
                .collect(),
            rail,
            width,
        );
        let path = std::rc::Rc::new(abs_path);
        out.extend(lines.into_iter().enumerate().map(|(row_idx, line)| {
            let image = (row_idx < box_row_count).then(|| ImageRow {
                path: path.clone(),
                row: row_idx as u16,
                size,
            });
            std::rc::Rc::new(ChatProjectedLine {
                line,
                source: None,
                action: exists.then(|| crate::keymap::Action::OpenImageViewer((*path).clone())),
                guide_action: None,
                image,
            })
        }));
    }
}

fn append_blank(out: &mut Vec<std::rc::Rc<ChatProjectedLine>>) {
    out.push(std::rc::Rc::new(ChatProjectedLine {
        line: Line::default(),
        source: None,
        action: None,
        guide_action: None,
        image: None,
    }));
}

/// Separator rows between two agent-side blocks carry the guide.
///
/// Blocks are separated by a blank row so they read as one at a time, but the guide is
/// what groups a turn; leaving the separator empty cut the `▎` column into dashes at every
/// message boundary. A gap beside a user block stays empty: `▌` opens a turn, and the
/// guide should not run through it.
fn carry_rail_through_gaps(out: &mut [std::rc::Rc<ChatProjectedLine>]) {
    let mut index = 0;
    while index < out.len() {
        if !out[index].line.spans.is_empty() {
            index += 1;
            continue;
        }
        let start = index;
        while index < out.len() && out[index].line.spans.is_empty() {
            index += 1;
        }
        if start == 0
            || index == out.len()
            || !starts_with_agent_rail(&out[start - 1])
            || !starts_with_agent_rail(&out[index])
        {
            continue;
        }
        for row in &mut out[start..index] {
            *row = std::rc::Rc::new(ChatProjectedLine {
                line: Line::from(Span::styled(QUIET_RAIL, fg(theme::BORDER))),
                source: None,
                action: None,
                guide_action: None,
                image: None,
            });
        }
    }
}

fn starts_with_agent_rail(row: &ChatProjectedLine) -> bool {
    row.line
        .spans
        .first()
        .is_some_and(|span| span.content == QUIET_RAIL)
}

fn starts_with_inner_guide(line: &Line<'_>) -> bool {
    line.spans
        .first()
        .is_some_and(|span| span.content == QUIET_RAIL)
        && line
            .spans
            .get(1)
            .is_some_and(|span| span.content == INNER_GUIDE)
}

/// Add rendered rows and map visible body text to the message block, applying
/// `base_char_offset` to source ranges (used by incremental streaming).
fn append_selectable_lines_with_offset(
    out: &mut Vec<std::rc::Rc<ChatProjectedLine>>,
    lines: Vec<Line<'static>>,
    block_key: usize,
    block_text: &str,
    base_char_offset: usize,
) {
    // Fast byte-slice path avoids allocating `Vec<char>` for the entire block
    // and every line when wrapped rows match verbatim slices of `block_text`.
    let mut byte_cursor = 0usize;
    let mut char_cursor = 0usize;
    let mut source_chars_lazy: Option<Vec<char>> = None;
    for line in lines {
        let full_text = line_text(&line);
        let (display_start, selectable) = if let Some(after_rail) = full_text
            .strip_prefix(RAIL)
            .or_else(|| full_text.strip_prefix(QUIET_RAIL))
        {
            if let Some(body) = after_rail.strip_prefix(INNER_GUIDE) {
                (RAIL.chars().count() + INNER_GUIDE.chars().count(), body)
            } else {
                (RAIL.chars().count(), after_rail)
            }
        } else {
            (0, full_text.as_str())
        };
        let candidate = selectable
            .trim_end_matches(' ')
            .trim_end_matches(STREAM_CURSOR)
            .trim_end_matches(' ');
        let source = if candidate.is_empty() {
            None
        } else if let Some(rel_byte) = block_text[byte_cursor..].find(candidate) {
            let match_byte = byte_cursor + rel_byte;
            let start_chars = char_cursor + block_text[byte_cursor..match_byte].chars().count();
            let match_chars = candidate.chars().count();
            let end_chars = start_chars + match_chars;
            byte_cursor = match_byte + candidate.len();
            char_cursor = end_chars;
            Some(ChatSourceRange {
                block: block_key,
                start: base_char_offset + start_chars,
                end: base_char_offset + end_chars,
                display_start,
                display_end: display_start + match_chars,
            })
        } else {
            let source_chars =
                source_chars_lazy.get_or_insert_with(|| block_text.chars().collect());
            find_display_source(source_chars, candidate, char_cursor, display_start).map(
                |(start, end, display_start)| {
                    if end > char_cursor {
                        let advance_bytes: usize = source_chars[char_cursor..end]
                            .iter()
                            .map(|c| c.len_utf8())
                            .sum();
                        byte_cursor = (byte_cursor + advance_bytes).min(block_text.len());
                        char_cursor = end;
                    }
                    ChatSourceRange {
                        block: block_key,
                        start: base_char_offset + start,
                        end: base_char_offset + end,
                        display_start,
                        display_end: display_start + end.saturating_sub(start),
                    }
                },
            )
        };
        out.push(std::rc::Rc::new(ChatProjectedLine {
            line,
            source,
            action: None,
            guide_action: None,
            image: None,
        }));
    }
}

/// Add rendered rows and map visible body text to the message block.
///
/// The block is the rendered plain-text projection of a message. Markdown
/// syntax is intentionally omitted from this projection, so selection copies
/// what the user can read rather than hidden formatting markers. Width-sensitive
/// decorations (table compression, horizontal rules) are projected at the
/// transcript width, keeping wrapped rows on screen selectable.
fn append_selectable_chunk(
    out: &mut Vec<std::rc::Rc<ChatProjectedLine>>,
    blocks: &mut Vec<ChatBlock>,
    lines: Vec<Line<'static>>,
    block_key: usize,
    block_text: String,
) {
    // Each message/group is appended once, and the streaming block has its own key.
    // Searching earlier blocks here makes cold layout quadratic in message count.
    append_selectable_lines_with_offset(out, lines, block_key, &block_text, 0);
    blocks.push(ChatBlock {
        key: block_key,
        text: std::rc::Rc::new(block_text),
    });
}

/// Plain-text projection a message's rows map to for selection and copy.
///
/// Both reasoning and regular messages project Markdown at the width their
/// rendered column uses, so wrapped rows stay selectable.
fn block_text_for_message(msg: &AiChatMessage, base: &std::path::Path, width: usize) -> String {
    if msg.source.as_deref() == Some("acp_reasoning") {
        plain_markdown_text_at(
            msg.reasoning_content.as_deref().unwrap_or_default(),
            inner_rail_body_width(width),
        )
    } else {
        // Tool results render one indent deeper than the message rail.
        let decor_width = if msg.role == AiRole::Tool {
            width.saturating_sub(QUIET_RAIL.width() + TOOL_RESULT_INDENT.width())
        } else {
            rail_body_width(width) as usize
        };
        plain_markdown_text_at(
            &shown_content(msg, base),
            decor_width.min(u16::MAX as usize) as u16,
        )
    }
}

/// Message text as the transcript shows it: a user message's image mentions
/// read as the same `[Image #N]` placeholders the draft showed, and the
/// images follow below the text.
fn shown_content<'a>(msg: &'a AiChatMessage, base: &std::path::Path) -> std::borrow::Cow<'a, str> {
    if msg.role == AiRole::User {
        let (shown, images) = crate::chat_images::collapse_mentions(&msg.content, base);
        if !images.is_empty() {
            return shown.into();
        }
    } else if msg.role == AiRole::Assistant {
        let (shown, images) = crate::chat_images::collapse_existing_images(&msg.content, base);
        if !images.is_empty() {
            return shown.into();
        }
    }
    msg.content.as_str().into()
}

fn selected_interval(
    projection: &ChatProjection,
    selection: ChatSelection,
    source: &ChatSourceRange,
) -> Option<(usize, usize)> {
    let anchor_block = projection.blocks.position(selection.anchor.block)?;
    let focus_block = projection.blocks.position(selection.focus.block)?;
    let (first_block, first_offset, last_block, last_offset) = if anchor_block < focus_block
        || (anchor_block == focus_block && selection.anchor.offset <= selection.focus.offset)
    {
        (
            anchor_block,
            selection.anchor.offset,
            focus_block,
            selection.focus.offset,
        )
    } else {
        (
            focus_block,
            selection.focus.offset,
            anchor_block,
            selection.anchor.offset,
        )
    };
    let source_block = projection.blocks.position(source.block)?;
    if source_block < first_block || source_block > last_block {
        return None;
    }
    let start = if source_block == first_block {
        first_offset
    } else {
        0
    };
    let end = if source_block == last_block {
        last_offset
    } else {
        projection.blocks.get(source_block)?.text.chars().count()
    };
    let start = start.max(source.start).min(source.end);
    let end = end.max(start).min(source.end);
    (start < end).then_some((start, end))
}

fn apply_selection(line: Line<'static>, range: std::ops::Range<usize>) -> Line<'static> {
    if range.start >= range.end {
        return line;
    }
    let patch = theme::selected_row(true);
    let line_style = line.style;
    let mut out = Vec::new();
    let mut char_index = 0;
    for span in line.spans {
        let text = span.content.to_string();
        let chars: Vec<char> = text.chars().collect();
        let span_start = char_index;
        let span_end = span_start + chars.len();
        let lo = range.start.max(span_start);
        let hi = range.end.min(span_end);
        if lo >= hi {
            out.push(span);
        } else {
            let lo = lo - span_start;
            let hi = hi - span_start;
            if lo > 0 {
                out.push(Span::styled(
                    chars[..lo].iter().collect::<String>(),
                    span.style,
                ));
            }
            out.push(Span::styled(
                chars[lo..hi].iter().collect::<String>(),
                span.style.patch(patch),
            ));
            if hi < chars.len() {
                out.push(Span::styled(
                    chars[hi..].iter().collect::<String>(),
                    span.style,
                ));
            }
        }
        char_index = span_end;
    }
    Line::from(out).style(line_style)
}

impl ChatProjection {
    fn selection_valid(&self, selection: ChatSelection) -> bool {
        let Some(anchor) = self.blocks.find(selection.anchor.block) else {
            return false;
        };
        let Some(focus) = self.blocks.find(selection.focus.block) else {
            return false;
        };
        anchor.text.chars().count() >= selection.anchor.offset
            && focus.text.chars().count() >= selection.focus.offset
            && fingerprint(&anchor.text) == selection.anchor.fingerprint
            && fingerprint(&focus.text) == selection.focus.fingerprint
    }

    fn anchor_at(&self, line_index: usize, column: usize) -> Option<ChatAnchor> {
        let line = self.lines.get(line_index)?;
        let source = line.source.as_ref()?;
        let line_text = line_text(&line.line);
        let display = line_text.chars().collect::<Vec<_>>();
        let start = source.display_start.min(display.len());
        let end = source.display_end.min(display.len());
        let char_column = if column <= start {
            0
        } else {
            let mut cells = 0;
            let mut index = start;
            while index < end {
                let width = display[index].width().unwrap_or(0);
                if column < cells + width + start {
                    break;
                }
                cells += width;
                index += 1;
            }
            index.saturating_sub(start)
        };
        Some(ChatAnchor {
            block: source.block,
            offset: (source.start + char_column).min(source.end),
            fingerprint: self
                .blocks
                .find(source.block)
                .map_or(0, |block| fingerprint(&block.text)),
        })
    }

    fn selected_text(&self, selection: ChatSelection) -> Option<String> {
        if !self.selection_valid(selection) {
            return None;
        }
        let anchor_index = self.blocks.position(selection.anchor.block)?;
        let focus_index = self.blocks.position(selection.focus.block)?;
        let (first_index, first_offset, last_index, last_offset) = if anchor_index < focus_index
            || (anchor_index == focus_index && selection.anchor.offset <= selection.focus.offset)
        {
            (
                anchor_index,
                selection.anchor.offset,
                focus_index,
                selection.focus.offset,
            )
        } else {
            (
                focus_index,
                selection.focus.offset,
                anchor_index,
                selection.anchor.offset,
            )
        };
        let slice = |text: &str, start: usize, end: usize| {
            text.chars()
                .skip(start)
                .take(end.saturating_sub(start))
                .collect::<String>()
        };
        if first_index == last_index {
            return Some(slice(
                &self.blocks.get(first_index)?.text,
                first_offset,
                last_offset,
            ));
        }
        let first_block = self.blocks.get(first_index)?;
        let mut result = slice(
            &first_block.text,
            first_offset,
            first_block.text.chars().count(),
        );
        for idx in (first_index + 1)..last_index {
            if let Some(block) = self.blocks.get(idx) {
                result.push_str("\n\n");
                result.push_str(&block.text);
            }
        }
        result.push_str("\n\n");
        result.push_str(&slice(&self.blocks.get(last_index)?.text, 0, last_offset));
        Some(result)
    }

    #[cfg(test)]
    fn highlighted_line(&self, index: usize, selection: Option<ChatSelection>) -> Line<'static> {
        to_static_line(self.highlighted_line_borrowed(index, selection))
    }

    /// Borrows spans from the cached line without cloning `String`s when no
    /// selection highlight touches `index`.
    fn highlighted_line_borrowed(
        &self,
        index: usize,
        selection: Option<ChatSelection>,
    ) -> Line<'_> {
        let line = &self.lines[index];
        let Some(selection) = selection else {
            return borrow_line(&line.line);
        };
        let Some(source) = line.source.as_ref() else {
            return borrow_line(&line.line);
        };
        let Some((start, end)) = selected_interval(self, selection, source) else {
            return borrow_line(&line.line);
        };
        apply_selection(
            line.line.clone(),
            source.display_start + start.saturating_sub(source.start)
                ..source.display_start + end.saturating_sub(source.start),
        )
    }
}

fn fg(color: ratatui::style::Color) -> Style {
    Style::default().fg(color)
}

fn muted() -> Style {
    theme::muted()
}

fn selected_row() -> Style {
    theme::selected_row(true)
}

/// Frame-clock helper shared by the animated glyphs below.
pub(super) fn frame_index(period_ms: u128, frames: usize) -> usize {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    (elapsed / period_ms) as usize % frames
}

/// Rotating half-circle spinner for in-flight tool calls.
fn tool_spinner_frame() -> &'static str {
    const FRAMES: [&str; 4] = ["◐", "◓", "◑", "◒"];
    FRAMES[frame_index(120, FRAMES.len())]
}

/// Compact 1-cell Braille spinner shown while the model is thinking.
pub(super) fn thinking_pulse_frame() -> &'static str {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    FRAMES[frame_index(100, FRAMES.len())]
}

fn shrink_left(area: Rect, cols: u16) -> Rect {
    let cols = cols.min(area.width);
    Rect::new(area.x + cols, area.y, area.width - cols, area.height)
}

/// Renders the agent sidebar: one row per agent with a status dot.
pub(super) fn render_agent_sidebar(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if area.width >= 5 && area.height >= 3 {
        app.clickable_regions
            .push(ClickableRegion::AiSidebarPane { rect: area });
    }
    super::pointer_controls::render_agent_sidebar(frame, app, area);
}

/// Renders the full chat panel: history, status row, optional slash-command
/// suggestions, and the input box.
///
/// `focused` controls the border highlight and whether the input box is live.
pub(super) fn render_chat_panel(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    focused: bool,
    placement: ChatPlacement,
) {
    if area.width < 10 || area.height < 3 {
        if placement == ChatPlacement::Tab {
            app.mention_popup_clipped = app.mention_popup.is_open();
        }
        return;
    }

    if app.daemon_sessions_loading() {
        frame.render_widget(
            Paragraph::new(crate::i18n::t("chat.sessions_loading")).centered(),
            area,
        );
        return;
    }
    if placement == ChatPlacement::Tab && app.ai_chat_empty {
        let block = theme::panel_block(Line::raw(""), false);
        frame.render_widget(block, area);
        render_chats_chip(frame, app, area, placement);
        app.mention_popup_clipped = false;
        return;
    }

    app.clickable_regions
        .push(ClickableRegion::ChatPane { rect: area });
    let title = chat_panel_title(app, area, placement);
    // A focused pane owns the bright outline. The live composer draws its own,
    // so the enclosing frame stays quiet while the user is typing and only
    // lights up when the chat pane is focused without the caret.
    let block = theme::panel_block(
        title,
        focused && !app.ai_input_focused && !app.ai_composer_button_focused,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    render_chat_title_rename_overlay(frame, app, area, placement);
    render_chats_chip(frame, app, area, placement);
    render_approval_badge(frame, app, area, placement);
    if inner.width == 0 || inner.height == 0 {
        if placement == ChatPlacement::Tab {
            app.mention_popup_clipped = app.mention_popup.is_open();
        }
        return;
    }

    let input_active = focused && app.ai_input_focused;
    let has_status = needs_chat_status(app) && inner.height >= 6;
    let has_context_bar = placement == ChatPlacement::Tab
        && !app.agent().attached_contexts.is_empty()
        && inner.height >= 7;
    // When both a status line and a context capsule are active, status sits on
    // its own quiet row above the capsule strip; otherwise status shares the
    // single meta strip directly above the composer.
    let status_above_height = u16::from(has_status && has_context_bar && inner.height >= 8);
    let queue_height = queue_dock_height(app.agent().chat.queue.len(), inner.height);
    let meta_height = 1u16;
    let toolbar_height = u16::from(inner.height >= 5);
    // The draft already shows `[Image #N]`. Polling here still starts the
    // header read and compression while the user is editing, without a
    // second filename row between the toolbar and the composer.
    let draft_attachments: Vec<(crate::chat_images::ImageMention, bool)> =
        if app.agent().input.is_empty() && app.agent().input_images.is_empty() {
            Vec::new()
        } else {
            crate::chat_images::draft_attachments(
                &app.agent().input,
                &app.agent().input_images,
                &app.project.root_dir,
            )
            .into_iter()
            .map(|mention| {
                let exists = app.chat_attachments.info(&mention.path).is_ok();
                (mention, exists)
            })
            .collect()
        };
    let dock_height = status_above_height + queue_height + meta_height + toolbar_height;
    let busy_with_payload = matches!(
        app.agent().status,
        AiStatus::Waiting | AiStatus::AwaitingApproval
    ) && (!app.agent().input.is_empty()
        || !app.agent().attached_contexts.is_empty());
    let compact_composer =
        placement == ChatPlacement::Tab && super::ai_sidebar_width(frame.area().width).is_none();
    let input_width = composer_text_width_for_state(
        inner.width,
        app.agent().input.is_empty(),
        busy_with_payload,
        compact_composer,
    );
    let input_rows =
        visual_line_count_for_width(&app.agent().input, input_width).min((inner.height / 3).max(3));
    let input_height = (input_rows + 2).min(inner.height.saturating_sub(dock_height));
    let filter = slash_filter(app, placement);
    let filtered_slash = filter
        .as_deref()
        .map(|f| app.matching_slash_commands(f))
        .unwrap_or_default();
    let suggestion_count = filtered_slash.len() as u16;
    let suggestion_height = if suggestion_count > 0 {
        (suggestion_count + 1).min(inner.height.saturating_sub(dock_height + input_height + 1))
    } else {
        0
    };
    let mention_items =
        if placement == ChatPlacement::Tab && suggestion_height == 0 && app.mention_popup.is_open()
        {
            let candidates = app.mention_candidates();
            Some(app.mention_popup.visible_items(&candidates))
        } else {
            None
        };
    let mention_height = mention_items.as_ref().map_or(0, |items| {
        let available = inner.height.saturating_sub(dock_height + input_height + 1);
        if available < 2 {
            0
        } else {
            let rows = items.len().clamp(1, 8) as u16;
            (rows + 1).min(available)
        }
    });
    if placement == ChatPlacement::Tab {
        app.mention_popup_clipped =
            app.mention_popup.is_open() && (mention_items.is_none() || mention_height < 2);
    }
    let chat_height = inner
        .height
        .saturating_sub(dock_height + suggestion_height + mention_height + input_height);
    render_chat_history(
        frame,
        app,
        shrink_left(Rect::new(inner.x, inner.y, inner.width, chat_height), 1),
        placement,
    );
    let mut dock_y = inner.y + chat_height;
    if status_above_height > 0 {
        render_chat_status(
            frame,
            app,
            shrink_left(Rect::new(inner.x, dock_y, inner.width, 1), 1),
        );
        dock_y += 1;
    }
    if queue_height > 0 {
        render_queue_dock(
            frame,
            app,
            Rect::new(
                inner.x + 1,
                dock_y,
                inner.width.saturating_sub(1),
                queue_height,
            ),
        );
        dock_y += queue_height;
    }
    if suggestion_height > 0 {
        render_slash_suggestions(
            frame,
            app,
            Rect::new(inner.x, dock_y, inner.width, suggestion_height),
            &filtered_slash,
        );
        dock_y += suggestion_height;
    } else if let Some(items) = mention_items.as_deref()
        && mention_height > 0
    {
        super::pointer_controls::render_mention_popup(
            frame,
            app,
            Rect::new(inner.x, dock_y, inner.width, mention_height),
            items,
        );
        dock_y += mention_height;
    }
    render_composer_meta_strip(
        frame,
        app,
        shrink_left(Rect::new(inner.x, dock_y, inner.width, 1), 1),
        has_context_bar,
        has_status && status_above_height == 0,
    );
    dock_y += 1;
    render_chat_input(
        frame,
        app,
        Rect::new(inner.x, dock_y, inner.width, input_height),
        input_active,
        compact_composer,
        &draft_attachments,
    );
    dock_y += input_height;
    if toolbar_height > 0 {
        render_chat_toolbar(
            frame,
            app,
            shrink_left(Rect::new(inner.x, dock_y, inner.width, 1), 1),
        );
    }
}

/// Renders the single airy strip directly above the composer border:
/// context capsules (or status when no capsules are active) on the left.
fn render_composer_meta_strip(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    show_capsules: bool,
    show_status: bool,
) {
    if area.is_empty() {
        return;
    }
    if show_capsules {
        render_context_capsule_bar(frame, app, area);
    } else if show_status {
        render_chat_status(frame, app, area);
    }
}

/// Accent color for each context capsule origin so `Explore`, `Issues`, and
/// `Test Points` remain scannable without heavy opaque slabs.
fn context_source_color(source: crate::ai_context::ContextSource) -> ratatui::style::Color {
    match source {
        crate::ai_context::ContextSource::Issues => theme::INFO,
        crate::ai_context::ContextSource::Explore => theme::WARNING,
        crate::ai_context::ContextSource::TestPoints => theme::PRIMARY,
        crate::ai_context::ContextSource::MindMap => theme::ACCENT,
        crate::ai_context::ContextSource::Feature => theme::SUCCESS,
    }
}

/// Renders mounted context capsules and the lightweight pending suggestion
/// directly above the AI composer. Clicking a pending suggestion mounts it;
/// clicking a mounted capsule detaches it.
fn render_context_capsule_bar(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let mounted: Vec<(crate::ai_context::ContextSource, String)> = app
        .agent()
        .attached_contexts
        .iter()
        .map(|capsule| (capsule.source, capsule.label.clone()))
        .collect();

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut x = area.x;
    let right = area.right();

    for (index, (source, label)) in mounted.iter().enumerate() {
        let remaining = right.saturating_sub(x) as usize;
        if remaining < 8 {
            break;
        }
        let tag = format!("[{}]", source.tag());
        let overhead = 1 + tag.width() + 1 + 4; // " " + tag + " " + "  × "
        let max_label = remaining.saturating_sub(overhead);
        let short_label = super::truncate_str(label, max_label);
        let pill_width = (overhead + short_label.width()).min(remaining) as u16;
        let rect = Rect::new(x, area.y, pill_width, 1);
        let hovered = app
            .mouse_position
            .is_some_and(|(mx, my)| rect.contains(ratatui::layout::Position::new(mx, my)));
        let bg = if hovered {
            theme::hover_fill(theme::ACTION_CHIP_PRIMARY_BG)
        } else {
            theme::ACTION_CHIP_PRIMARY_BG
        };
        let src_color = context_source_color(*source);
        app.clickable_regions.push(ClickableRegion::ActionButton {
            rect,
            action: crate::keymap::Action::AiRemoveAttachedContext(index),
            modal: false,
        });
        spans.push(Span::styled(" ", Style::default().bg(bg)));
        spans.push(Span::styled(
            tag,
            Style::default()
                .fg(src_color)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" {short_label}"),
            Style::default().fg(theme::FG).bg(bg),
        ));
        spans.push(Span::styled(
            "  × ",
            Style::default()
                .fg(if hovered { theme::ERROR } else { theme::MUTED })
                .bg(bg),
        ));
        x = x.saturating_add(pill_width);
        if x < right {
            spans.push(Span::raw(" "));
            x = x.saturating_add(1);
        }
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Builds the top-border title and registers the session ID as a copy target.
///
/// The Chats toggle sits at the top-left (painted over the leading reserved cells),
/// the conversation title and session ID follow directly without a redundant
/// "AI Chat" prefix, and Teshi's host-level approval badge owns the top-right.
fn chat_panel_title(app: &mut App, area: Rect, placement: ChatPlacement) -> Line<'static> {
    let title_x = area.x + 1;
    let approval_reserve = approval_badge_reserve(app, area, placement);
    let chats_reserve = chats_chip_reserve(app, area, placement);
    // `title` starts at `area.x + 1` and includes the leading space reserved for
    // the top-left Chats chip; stop before the top-right approval badge.
    let room = area.width.saturating_sub(2 + approval_reserve) as usize;

    let mut title = Line::default();
    if chats_reserve > 0 {
        let pad = (chats_reserve as usize).min(room);
        if pad > 0 {
            title.push_span(Span::raw(" ".repeat(pad)));
        }
    } else if room > 0 {
        title.push_span(Span::raw(" "));
    }

    // The conversation title is the panel's identity, but the session ID must
    // stay copyable on narrow panels: reserve its room before fitting the
    // title, and truncate the title with an ellipsis when they compete.
    let conversation = app.agent().title.clone();
    let has_session_id = app.agent().session_id().is_some();
    let id_reserve = app
        .agent()
        .session_id()
        .map(|id| id.width() + " · ".width() + 1)
        .unwrap_or(0)
        .min(room.saturating_sub(title.width()));
    let title_room = room.saturating_sub(title.width() + id_reserve);
    let mut showed_conversation = false;
    if !conversation.is_empty() && title_room >= 2 {
        let text = super::truncate_str(&conversation, title_room.saturating_sub(1));
        if !text.is_empty() {
            let text_start = title_x + title.width() as u16;
            let text_width = text.width() as u16;
            let title_rect = Rect::new(text_start, area.y, text_width.max(1), 1);
            let hovered = app
                .mouse_position
                .is_some_and(|(x, y)| title_rect.contains(ratatui::layout::Position::new(x, y)));
            let title_style = if hovered {
                fg(theme::PRIMARY).add_modifier(Modifier::BOLD)
            } else {
                fg(theme::FG).add_modifier(Modifier::BOLD)
            };
            app.clickable_regions
                .push(ClickableRegion::ChatPanelTitle { rect: title_rect });
            title.push_span(Span::styled(text, title_style));
            title.push_span(Span::raw(" "));
            showed_conversation = true;
        }
    } else if conversation.is_empty()
        && placement == ChatPlacement::Embedded
        && !has_session_id
        && title_room >= 2
    {
        let fallback = crate::i18n::t("chat.panel.title").trim();
        let text = super::truncate_str(fallback, title_room.saturating_sub(1));
        if !text.is_empty() {
            title.push_span(Span::styled(
                text,
                fg(theme::FG).add_modifier(Modifier::BOLD),
            ));
            title.push_span(Span::raw(" "));
            showed_conversation = true;
        }
    }
    if let Some(id) = app.agent().session_id().map(str::to_owned) {
        let used = title.width();
        let id_with_gap = id.width() + " ".width();
        let prefixes: [&str; 2] = if showed_conversation {
            [crate::i18n::t("chat.session.prefix"), "· "]
        } else {
            [crate::i18n::t("chat.session.prefix"), ""]
        };
        let prefix = prefixes
            .into_iter()
            .find(|prefix| used + prefix.width() + id_with_gap <= room);
        if let Some(prefix) = prefix {
            let rect = Rect::new(
                title_x + (used + prefix.width()) as u16,
                area.y,
                id.width() as u16,
                1,
            );
            let mut id_style = fg(theme::PRIMARY);
            if app
                .mouse_position
                .is_some_and(|(x, y)| rect.contains(ratatui::layout::Position::new(x, y)))
            {
                id_style = id_style.bg(theme::HOVER_BG);
            }
            app.clickable_regions.push(ClickableRegion::ActionButton {
                rect,
                action: crate::keymap::Action::AiCopySessionId,
                modal: false,
            });
            if !prefix.is_empty() {
                title.push_span(Span::styled(prefix, muted()));
            }
            title.push_span(Span::styled(id, id_style));
            title.push_span(Span::raw(" "));
        }
    }
    let mut optional = Vec::new();
    if !app.agent_registry.uses_builtin_fallback()
        && (app.agent().backend_selected || app.agent().effective_is_connected())
    {
        optional.push(crate::i18n::fill(
            crate::i18n::t("chat.agent.suffix"),
            &[("name", &app.active_agent_profile().name)],
        ));
    }
    for segment in optional {
        if title.width() + segment.width() <= room {
            title.push_span(Span::styled(segment, muted()));
        }
    }
    title
}

/// Renders a single-line inline title editor with horizontal scroll, block
/// caret, and IME hardware cursor anchoring.
pub(super) fn render_inline_title_editor(
    frame: &mut Frame<'_>,
    app: &mut App,
    rect: Rect,
    buffer: &str,
    cursor: usize,
) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let chars: Vec<char> = buffer.chars().collect();
    let cursor = cursor.min(chars.len());
    let max_prefix_cols = usize::from(rect.width).saturating_sub(1);
    let mut start_char = 0usize;
    let mut prefix_cols: usize = chars[..cursor]
        .iter()
        .map(|ch| ch.width().unwrap_or(0))
        .sum();
    while prefix_cols > max_prefix_cols && start_char < cursor {
        prefix_cols = prefix_cols.saturating_sub(chars[start_char].width().unwrap_or(0));
        start_char += 1;
    }
    let mut visible = String::new();
    let mut used_cols = 0usize;
    let max_cols = usize::from(rect.width);
    for &ch in &chars[start_char..] {
        let w = ch.width().unwrap_or(0);
        if used_cols + w > max_cols {
            break;
        }
        visible.push(ch);
        used_cols += w;
    }
    if used_cols < max_cols {
        visible.push_str(&" ".repeat(max_cols - used_cols));
    }
    frame.render_widget(
        Paragraph::new(visible).style(theme::input_style(true)),
        rect,
    );
    let caret_x = rect.x.saturating_add(prefix_cols as u16);
    if caret_x < rect.right() {
        let under = chars.get(cursor).copied();
        let caret_width = under.and_then(UnicodeWidthChar::width).unwrap_or(1).max(1) as u16;
        let caret_style = Style::default()
            .fg(theme::CURSOR_FG)
            .bg(theme::CURSOR_BG)
            .add_modifier(Modifier::BOLD);
        for dx in 0..caret_width {
            if caret_x + dx < rect.right() {
                frame.buffer_mut()[(caret_x + dx, rect.y)].set_style(caret_style);
            }
        }
        frame.set_cursor_position((caret_x, rect.y));
    }
    app.agent_title_rename_rect = Some((rect, start_char));
}

/// Draws the inline rename box over the chat panel's top title bar when
/// renaming was started by double-clicking the header title.
fn render_chat_title_rename_overlay(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    placement: ChatPlacement,
) {
    let Some((buffer, cursor)) = app.agent_title_rename.as_ref().and_then(|rename| {
        (rename.origin == crate::app::AgentTitleRenameOrigin::ChatTitle
            && rename.agent_id == app.agent().id)
            .then(|| (rename.buffer.clone(), rename.cursor))
    }) else {
        return;
    };
    let title_x = area.x + 1;
    let chats_reserve = chats_chip_reserve(app, area, placement);
    let left_offset = if chats_reserve > 0 { chats_reserve } else { 1 };
    let approval_reserve = approval_badge_reserve(app, area, placement);
    let max_right = area.right().saturating_sub(1 + approval_reserve);
    let edit_x = title_x.saturating_add(left_offset);
    let avail = max_right.saturating_sub(edit_x);
    if avail < 4 {
        return;
    }
    let desired = (buffer.width() as u16 + 4).clamp(16, 40).min(avail);
    let edit_rect = Rect::new(edit_x, area.y, desired, 1);
    render_inline_title_editor(frame, app, edit_rect, &buffer, cursor);
}

/// Warnings and recovery remain visible; ordinary progress already lives in the transcript.
fn needs_chat_status(app: &App) -> bool {
    matches!(
        app.agent().status,
        AiStatus::AwaitingApproval | AiStatus::Error
    ) || app.agent().task_interrupted()
        || (app.agent().status == AiStatus::Idle
            && !app.agent().mirrored_connecting
            && !app.agent().effective_is_connected())
}

/// Quiet agent/model/mode controls bar rendered cleanly beneath the composer.
///
/// Agent identity stays on the left. The working directory sits on the right,
/// where the ACP Settings chip used to live.
fn render_chat_toolbar(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if area.is_empty() {
        return;
    }
    let dir_badge = composer_dir_badge_for_area(app, area);
    let dir_width = dir_badge.as_ref().map_or(0, |(_, width)| *width);
    let controls_width = area
        .width
        .saturating_sub(if dir_width > 0 { dir_width + 1 } else { 0 });
    let controls = Rect::new(area.x, area.y, controls_width, 1);
    if app.agent().effective_acp_controls().is_some() {
        crate::acp_controls::render_bar(frame, app, controls);
    } else {
        render_native_controls(frame, app, controls);
    }
    if let Some((label, width)) = dir_badge {
        render_composer_dir_badge(frame, app, area, label, width);
    }
}

fn render_native_controls(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if area.is_empty() {
        return;
    }
    let full_agent = if app.agent().backend_selected || app.agent().effective_is_connected() {
        crate::i18n::t("chat.agent_native")
    } else {
        crate::i18n::t("chat.agent")
    };
    let compact_agent = crate::i18n::t("chat.agent.compact");
    let full_agent_display = format!(" {} ", full_agent.trim());
    let compact_agent_display = format!(" {} ", compact_agent.trim());
    let min_model_slot = (crate::i18n::t("chat.model.compact").width() as u16).saturating_add(3);
    // Step down the Agent label when narrow so the Model picker stays beside it.
    let agent_display =
        if (full_agent_display.width() as u16).saturating_add(min_model_slot) <= area.width {
            full_agent_display
        } else if (compact_agent_display.width() as u16) <= area.width {
            compact_agent_display
        } else {
            full_agent_display
        };

    let mut x = area.x;
    let agent_w = agent_display.width() as u16;
    if x.saturating_add(agent_w) <= area.right() {
        let rect = Rect::new(x, area.y, agent_w, 1);
        let hovered = app
            .mouse_position
            .is_some_and(|(mx, my)| rect.contains(ratatui::layout::Position::new(mx, my)));
        let mut style = fg(theme::PRIMARY).add_modifier(Modifier::BOLD);
        if hovered {
            style = style.bg(theme::HOVER_BG);
        }
        frame.render_widget(Paragraph::new(agent_display).style(style), rect);
        app.clickable_regions.push(ClickableRegion::ActionButton {
            rect,
            action: crate::keymap::Action::AiOpenAgentSelector,
            modal: false,
        });
        x += agent_w;
    }

    // Dynamically size the Model chip from the remaining toolbar columns so it
    // stays clickable even on 36-col phone screens.
    let remaining = area.right().saturating_sub(x);
    let has_sep = x > area.x;
    let sep_w = u16::from(has_sep);
    if remaining > sep_w + 3 {
        let model_raw = app
            .active_model_label
            .as_deref()
            .unwrap_or(crate::i18n::t("chat.model.select"));
        let chip_budget = remaining.saturating_sub(sep_w);
        let prefix_template = crate::i18n::fill(crate::i18n::t("chat.model"), &[("model", "")]);
        let prefix_w = prefix_template.trim().width() as u16;
        let model_display = if chip_budget >= prefix_w + 5 {
            let name_budget = chip_budget.saturating_sub(prefix_w + 2) as usize;
            let short = activity_summary(model_raw, name_budget);
            let filled = crate::i18n::fill(crate::i18n::t("chat.model"), &[("model", &short)]);
            format!(" {} ", filled.trim())
        } else {
            let name_budget = chip_budget.saturating_sub(2) as usize;
            let short = if app.active_model_label.is_some() && name_budget >= 4 {
                activity_summary(model_raw, name_budget)
            } else {
                activity_summary(crate::i18n::t("chat.model.compact"), name_budget)
            };
            format!(" {} ", short.trim())
        };
        let model_w = model_display.width() as u16;
        if x.saturating_add(sep_w + model_w) <= area.right() {
            if has_sep {
                frame.render_widget(
                    Paragraph::new("·").style(fg(theme::BORDER)),
                    Rect::new(x, area.y, 1, 1),
                );
                x += 1;
            }
            let rect = Rect::new(x, area.y, model_w, 1);
            let hovered = app
                .mouse_position
                .is_some_and(|(mx, my)| rect.contains(ratatui::layout::Position::new(mx, my)));
            let mut style = fg(theme::FG);
            if hovered {
                style = style.bg(theme::HOVER_BG);
            }
            frame.render_widget(Paragraph::new(model_display).style(style), rect);
            app.clickable_regions.push(ClickableRegion::ActionButton {
                rect,
                action: crate::keymap::Action::ModelPanelOpen,
                modal: false,
            });
            x += model_w;
        }
    }
    if app.agent().effective_is_connected()
        && app.agent().status == AiStatus::Idle
        && x + 7 <= area.right()
    {
        frame.render_widget(
            Paragraph::new("·").style(fg(theme::BORDER)),
            Rect::new(x, area.y, 1, 1),
        );
        frame.render_widget(
            Paragraph::new(format!(" {}", crate::i18n::t("chat.ready"))).style(muted()),
            Rect::new(x + 1, area.y, 6, 1),
        );
    }
}

/// Structured segments of Teshi's top-right host-level approval chip.
///
/// Shown for BOTH Native and ACP backends so Teshi's own approval policy always
/// takes visual precedence over backend-specific controls in the bottom bar.
struct ApprovalBadgeParts {
    prefix: String,
    value: String,
    chevron: &'static str,
}

impl ApprovalBadgeParts {
    fn total_width(&self) -> usize {
        // Leading pad + prefix + value + chevron + trailing pad.
        1 + self.prefix.width() + self.value.width() + self.chevron.width() + 1
    }
}

fn approval_badge_parts(
    app: &App,
    area: Rect,
    placement: ChatPlacement,
) -> Option<ApprovalBadgeParts> {
    if area.width < 14 {
        return None;
    }
    let overridden = app.is_acp_policy_env_overridden();
    let mode = app.effective_approval_mode();
    let mode_label = super::approval_mode_label(mode);
    let value = if overridden {
        format!("{mode_label} ({})", crate::i18n::t("approval.badge.env"))
    } else {
        mode_label.to_owned()
    };
    let chats_reserve = chats_chip_reserve(app, area, placement);
    let available = area.width.saturating_sub(chats_reserve + 4) as usize;
    let full = ApprovalBadgeParts {
        prefix: crate::i18n::t("approval.badge.prefix").to_owned(),
        value: value.clone(),
        chevron: " ▾",
    };
    if area.width >= 56 && full.total_width() <= available {
        return Some(full);
    }
    let compact = ApprovalBadgeParts {
        prefix: String::new(),
        value: value.clone(),
        chevron: " ▾",
    };
    if area.width >= 24 && compact.total_width() <= available {
        return Some(compact);
    }
    let minimal = ApprovalBadgeParts {
        prefix: String::new(),
        value,
        chevron: "",
    };
    (minimal.total_width() <= available).then_some(minimal)
}

/// Columns reserved on the top border for the top-right approval badge and its border gap.
fn approval_badge_reserve(app: &App, area: Rect, placement: ChatPlacement) -> u16 {
    approval_badge_parts(app, area, placement)
        .map(|parts| parts.total_width() as u16 + 2)
        .unwrap_or(0)
}

/// Draws Teshi's host-level approval-mode pill on the panel's top-right border
/// and registers it as a click target that opens the approval picker.
fn render_approval_badge(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    placement: ChatPlacement,
) {
    let Some(parts) = approval_badge_parts(app, area, placement) else {
        return;
    };
    let width = parts.total_width() as u16;
    // Keep one border cell plus one corner cell to the right of the pill.
    let badge_x = area.right().saturating_sub(width + 2);
    let left_floor = area.x + 1 + chats_chip_reserve(app, area, placement);
    if badge_x <= left_floor {
        return;
    }
    let col_right = badge_x + width;
    app.clickable_regions.push(ClickableRegion::ApprovalBadge {
        row_y: area.y,
        col_x: badge_x,
        col_right,
    });

    let mode = app.effective_approval_mode();
    // Pointer hover is painted once globally by `ui::render_pointer_feedback`
    // for `ClickableRegion::ApprovalBadge`, so render the resting pill here.
    let line = if mode.requires_manual_approval() {
        let bg = theme::CHAT_CHIP_BG;
        let mut spans = vec![Span::styled(" ", Style::default().bg(bg))];
        if !parts.prefix.is_empty() {
            spans.push(Span::styled(
                parts.prefix,
                Style::default().fg(theme::MUTED).bg(bg),
            ));
        }
        spans.push(Span::styled(
            parts.value,
            Style::default()
                .fg(theme::FG)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ));
        if !parts.chevron.is_empty() {
            spans.push(Span::styled(
                parts.chevron,
                Style::default().fg(theme::MUTED).bg(bg),
            ));
        }
        spans.push(Span::styled(" ", Style::default().bg(bg)));
        Line::from(spans)
    } else {
        let bg = if mode.auto_accepts() {
            theme::WARNING
        } else {
            theme::ERROR
        };
        let text = format!(" {}{}{} ", parts.prefix, parts.value, parts.chevron);
        let style = Style::default()
            .fg(theme::CHIP_FG)
            .bg(bg)
            .add_modifier(Modifier::BOLD);
        Line::from(Span::styled(text, style))
    };
    frame.render_widget(Paragraph::new(line), Rect::new(badge_x, area.y, width, 1));
}

/// Builds the title-bar Chats chip label, adding a compact background-activity
/// indicator when other conversations are working or awaiting approval.
fn chats_chip_label(app: &App, area: Rect, placement: ChatPlacement) -> Option<String> {
    if placement != ChatPlacement::Tab || area.width < 18 {
        return None;
    }
    let mut awaiting = 0usize;
    let mut working = 0usize;
    for (idx, agent) in app.agents.iter().enumerate() {
        if idx == app.selected_agent {
            continue;
        }
        if agent.is_awaiting_approval() {
            awaiting += 1;
        } else if agent.is_working() {
            working += 1;
        }
    }
    let base = crate::i18n::t("chat.chats_chip");
    let badge = if awaiting > 0 {
        format!(" ◆{awaiting}")
    } else if working > 0 {
        format!(" ·{working}")
    } else {
        String::new()
    };
    let with_badge = if badge.is_empty() {
        format!("{base} ")
    } else {
        format!("{base}{badge} ")
    };
    if area.width >= 44 {
        Some(with_badge)
    } else if awaiting > 0 {
        Some(" ≡◆ ".to_string())
    } else if working > 0 {
        Some(format!(" ≡·{working} "))
    } else {
        Some(" ≡ ".to_string())
    }
}

/// Columns reserved on the chat title for the Chats chip, including a gap.
fn chats_chip_reserve(app: &App, area: Rect, placement: ChatPlacement) -> u16 {
    let Some(label) = chats_chip_label(app, area, placement) else {
        return 0;
    };
    let width = label.width() as u16;
    if width == 0 { 0 } else { width + 1 }
}

/// Title-bar toggle for the agent sidebar on the AI tab.
///
/// Sits at the top-left of the chat border right beside the sidebar it controls.
/// Always shown on the AI tab — on narrow screens (< 92 cols) it opens the
/// full-width Chats drawer so mobile users can still switch chats.
fn render_chats_chip(frame: &mut Frame<'_>, app: &mut App, area: Rect, placement: ChatPlacement) {
    let Some(label) = chats_chip_label(app, area, placement) else {
        return;
    };
    let width = label.width() as u16;
    if width == 0 {
        return;
    }
    let chip_x = area.x + 1;
    if chip_x.saturating_add(width) >= area.right() {
        return;
    }
    let rect = Rect::new(chip_x, area.y, width, 1);
    app.clickable_regions.push(ClickableRegion::ActionButton {
        rect,
        action: crate::keymap::Action::AiToggleSidebar,
        modal: false,
    });
    let mut style = fg(theme::PRIMARY).bg(theme::CHAT_CHIP_BG);
    if app
        .mouse_position
        .is_some_and(|(x, y)| rect.contains(ratatui::layout::Position::new(x, y)))
    {
        style = style.bg(theme::HOVER_BG);
    }
    frame.render_widget(Paragraph::new(Line::styled(label, style)), rect);
}

/// Replaces the trailing cells of a code block's language row with the copy
/// affordance. The label is drawn here, after selection mapping, so it never
/// becomes part of the copied chat text.
fn overlay_copy_label(line: &mut Line<'static>, width: u16, hovered: bool) {
    let label_width = crate::markdown::CODE_COPY_LABEL.width() as u16;
    let target = width.saturating_sub(label_width);
    let current = line.width() as u16;
    let mut rendered = std::mem::take(line);
    if current > target {
        rendered = super::truncate_line_to_cols(rendered, target);
    } else if current < target {
        rendered
            .spans
            .push(Span::raw(" ".repeat((target - current) as usize)));
    }
    let style = if hovered {
        fg(theme::PRIMARY).add_modifier(Modifier::BOLD)
    } else {
        fg(theme::MUTED)
    };
    rendered
        .spans
        .push(Span::styled(crate::markdown::CODE_COPY_LABEL, style));
    *line = rendered;
}

/// Computes the column offset and display width for an inline `[copy]` button
/// placed immediately after the message's role/timestamp header.
fn inline_copy_layout(line: &Line<'_>, width: u16) -> (u16, u16) {
    let label_width = (crate::markdown::CODE_COPY_LABEL.width() as u16).min(width);
    let trimmed_width = line_text(line).trim_end().width() as u16;
    let x_offset = if trimmed_width.saturating_add(1).saturating_add(label_width) <= width {
        trimmed_width.saturating_add(1)
    } else {
        width.saturating_sub(label_width)
    };
    (x_offset, label_width)
}

/// Overlays the inline `[copy]` affordance right after a message's role and
/// timestamp, after selection mapping so dragging never copies the button text.
fn overlay_inline_copy_label(line: &mut Line<'static>, width: u16, x_offset: u16, hovered: bool) {
    let label_width = (crate::markdown::CODE_COPY_LABEL.width() as u16).min(width);
    let row_bg = line.spans.last().and_then(|span| span.style.bg);
    let mut rendered = std::mem::take(line);
    let current = rendered.width() as u16;
    if current > x_offset {
        rendered = super::truncate_line_to_cols(rendered, x_offset);
    } else if current < x_offset {
        let pad_style = row_bg.map_or_else(Style::default, |bg| Style::default().bg(bg));
        rendered.spans.push(Span::styled(
            " ".repeat((x_offset - current) as usize),
            pad_style,
        ));
    }
    let mut style = if hovered {
        fg(theme::PRIMARY).add_modifier(Modifier::BOLD)
    } else {
        fg(theme::MUTED)
    };
    if let Some(bg) = row_bg {
        style = style.bg(bg);
    }
    rendered
        .spans
        .push(Span::styled(crate::markdown::CODE_COPY_LABEL, style));
    if let Some(bg) = row_bg {
        let after = x_offset.saturating_add(label_width);
        if after < width {
            rendered.spans.push(Span::styled(
                " ".repeat((width - after) as usize),
                Style::default().bg(bg),
            ));
        }
    }
    *line = rendered;
}

/// Returns the most recent user message whose header has scrolled above `start`.
fn sticky_user_message_anchor(
    projection: &ChatProjection,
    start: usize,
) -> Option<&UserMessageAnchor> {
    let idx = projection
        .user_anchors
        .partition_point(|anchor| anchor.line_index < start);
    idx.checked_sub(1)
        .and_then(|i| projection.user_anchors.get(i))
}

/// Renders the Codex-style top sticky bar showing the scrolled-off user prompt;
/// clicking it jumps the chat history back to that prompt's starting row.
fn render_sticky_user_message_bar(
    frame: &mut Frame<'_>,
    app: &mut App,
    rect: Rect,
    anchor: &UserMessageAnchor,
) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let hovered = app
        .mouse_position
        .is_some_and(|(mx, my)| rect.contains(ratatui::layout::Position::new(mx, my)));
    let bg = theme::CHAT_USER_BG;
    let rail_style = Style::default()
        .fg(if hovered {
            theme::PRIMARY
        } else {
            theme::ACCENT
        })
        .bg(bg)
        .add_modifier(Modifier::BOLD);
    let prefix = "▌ ↑ ";
    let mut used = prefix.width();
    let mut spans = vec![Span::styled(prefix, rail_style)];
    if let Some(ts) = &anchor.timestamp {
        let ts_piece = format!("{ts} ");
        if used + ts_piece.width() + 2 <= rect.width as usize {
            used += ts_piece.width();
            spans.push(Span::styled(ts_piece, muted().bg(bg)));
        }
    }
    let remaining = (rect.width as usize).saturating_sub(used);
    let preview = activity_summary(&anchor.preview, remaining);
    let preview_width = preview.width();
    let preview_style = if hovered {
        Style::default()
            .fg(theme::PRIMARY)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme::FG).bg(bg)
    };
    spans.push(Span::styled(preview, preview_style));
    let tail_pad = (rect.width as usize).saturating_sub(used + preview_width);
    if tail_pad > 0 {
        spans.push(Span::styled(
            theme::spaces_cow(tail_pad),
            Style::default().bg(bg),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
    app.clickable_regions.push(ClickableRegion::ActionButton {
        rect,
        action: crate::keymap::Action::AiJumpToLine(anchor.line_index),
        modal: false,
    });
}

/// Returns the projected line indices of all user message anchors for the
/// selected agent, reusing the chat layout cache when warm.
pub(crate) fn chat_turn_anchors(app: &mut App) -> Vec<usize> {
    let width = app
        .chat_history_rect
        .map_or(80, |rect| usize::from(rect.width).max(20));
    let height = app
        .chat_history_rect
        .map_or(24, |rect| usize::from(rect.height).max(4));
    let placement = if app.active_tab == crate::app::MainTab::MindMap {
        ChatPlacement::Embedded
    } else {
        ChatPlacement::Tab
    };
    let projection = build_chat_projection(app, width, height, placement);
    projection
        .user_anchors
        .iter()
        .map(|anchor| anchor.line_index)
        .collect()
}

/// Returns projected line indices matching `query` (case-insensitive) in the
/// active conversation.
pub(crate) fn chat_search_matches(app: &mut App, query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let width = app
        .chat_history_rect
        .map_or(80, |rect| usize::from(rect.width).max(20));
    let height = app
        .chat_history_rect
        .map_or(24, |rect| usize::from(rect.height).max(4));
    let placement = if app.active_tab == crate::app::MainTab::MindMap {
        ChatPlacement::Embedded
    } else {
        ChatPlacement::Tab
    };
    let projection = build_chat_projection(app, width, height, placement);
    (0..projection.lines.len())
        .filter(|&idx| {
            line_text(&projection.lines[idx].line)
                .to_lowercase()
                .contains(&needle)
        })
        .collect()
}

/// Renders the inline in-conversation search bar at the top of chat history.
fn render_chat_search_bar(frame: &mut Frame<'_>, app: &App, rect: Rect) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let query = app.chat_search_query.text();
    let count = app.chat_search_matches.len();
    let count_text = if query.trim().is_empty() {
        String::new()
    } else if count == 0 {
        "  no match".to_string()
    } else {
        let cur = app.chat_search_match_idx.map_or(1, |i| i + 1).min(count);
        format!("  {cur}/{count}")
    };
    let hint = if app.chat_search_active {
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
    if app.chat_search_active {
        let (before, after) = app.chat_search_query.split_at_cursor();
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
        let count_color = if count == 0 {
            theme::ERROR
        } else {
            theme::SUCCESS
        };
        spans.push(Span::styled(
            count_text,
            Style::default()
                .fg(count_color)
                .bg(theme::FOOTER_BG)
                .add_modifier(Modifier::BOLD),
        ));
    }
    spans.push(Span::styled(hint, muted().bg(theme::FOOTER_BG)));
    let line = super::pad_line_to_width(
        super::truncate_line_to_cols(Line::from(spans), rect.width),
        rect.width,
        Style::default().bg(theme::FOOTER_BG),
    );
    frame.render_widget(Paragraph::new(line), rect);
}

/// Renders the scrolled chat history plus a thin scrollbar on the right.
fn render_chat_history(frame: &mut Frame<'_>, app: &mut App, area: Rect, placement: ChatPlacement) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let show_search_bar = (app.chat_search_active
        || !app.chat_search_query.text().trim().is_empty())
        && area.height >= 2;
    let area = if show_search_bar {
        let [search_row, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
        render_chat_search_bar(frame, app, search_row);
        rest
    } else {
        area
    };
    let [body_full, scrollbar_full] =
        Layout::horizontal([Constraint::Min(1), Constraint::Length(1)]).areas(area);
    let projection = build_chat_projection(
        app,
        body_full.width as usize,
        body_full.height as usize,
        placement,
    );
    app.chat_user_anchor_lines = projection
        .user_anchors
        .iter()
        .map(|anchor| anchor.line_index)
        .collect();
    let search_query = app.chat_search_query.text().trim().to_string();
    let search_needle = search_query.to_lowercase();
    if !search_needle.is_empty() {
        let matches: Vec<usize> = (0..projection.lines.len())
            .filter(|&idx| {
                line_text(&projection.lines[idx].line)
                    .to_lowercase()
                    .contains(&search_needle)
            })
            .collect();
        app.chat_search_matches = matches;
        if let Some(idx) = app.chat_search_match_idx
            && idx >= app.chat_search_matches.len()
        {
            app.chat_search_match_idx = (!app.chat_search_matches.is_empty()).then_some(0);
        }
    } else if !app.chat_search_matches.is_empty() {
        app.chat_search_matches.clear();
        app.chat_search_match_idx = None;
    }
    let active_match_line = app
        .chat_search_match_idx
        .and_then(|idx| app.chat_search_matches.get(idx).copied());
    let total = projection.lines.len();
    let initial_max_start = total.saturating_sub(body_full.height as usize);
    let initial_start = app.agent().chat_scroll_start(initial_max_start);
    let sticky_anchor = (area.height >= 4 && body_full.width >= 12)
        .then(|| sticky_user_message_anchor(&projection, initial_start).cloned())
        .flatten();
    let (body, scrollbar) = if let Some(anchor) = sticky_anchor.as_ref() {
        let [sticky_row, history_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
        let sticky_rect = Rect::new(sticky_row.x, sticky_row.y, body_full.width, 1);
        render_sticky_user_message_bar(frame, app, sticky_rect, anchor);
        let [body, scrollbar] =
            Layout::horizontal([Constraint::Min(1), Constraint::Length(1)]).areas(history_area);
        (body, scrollbar)
    } else {
        (body_full, scrollbar_full)
    };
    app.chat_history_rect = Some(body);
    let raw_selection = app.chat_selection;
    let selection_is_valid = raw_selection.is_some_and(|selection| {
        selection.agent_id == app.selected_agent && projection.selection_valid(selection)
    });
    let selection = raw_selection.filter(|_| selection_is_valid);
    if app.chat_selection.is_some() && selection.is_none() {
        app.chat_selection = None;
        app.chat_selection_dragging = false;
    }

    // Lines are already wrapped, so the row count is exact. When the user is
    // pinned to the bottom (`scroll_anchor_top` is `None` and `scroll_offset`
    // is `0`), new output stays followed automatically. Once the user scrolls
    // up, `scroll_anchor_top` locks the first visible row so streaming output
    // below never drifts or jitters the viewport, while `scroll_offset` stays
    // synchronized with `max_start - start`.
    let height = body.height as usize;
    let max_start = total.saturating_sub(height);
    app.chat_max_scroll = Some((app.selected_agent, max_start));
    let start = app.agent().chat_scroll_start(max_start);
    let clamped_offset = max_start.saturating_sub(start);
    {
        let agent = app.agent_mut();
        agent.scroll_offset = clamped_offset;
        agent.scroll_anchor_top = (clamped_offset > 0).then_some(start);
    }
    let copy_width = (crate::markdown::CODE_COPY_LABEL.width() as u16).min(body.width);
    let end = start.saturating_add(height).min(total);
    let mouse_pos = app.mouse_position;
    let guide_x_start = body.x.saturating_add(QUIET_RAIL.width() as u16);
    let guide_x_end = guide_x_start
        .saturating_add(INNER_GUIDE.width() as u16)
        .min(body.right());
    let hovered_toggle_action = mouse_pos.and_then(|(mx, my)| {
        if my < body.y || my >= body.y.saturating_add((end - start) as u16) {
            return None;
        }
        let index = start + usize::from(my - body.y);
        let projected = &projection.lines[index];
        if let Some(action) = projected
            .action
            .as_ref()
            .filter(|action| is_fold_toggle_action(action))
            && mx >= body.x
            && mx < body.right()
        {
            return Some(action.clone());
        }
        if let Some(action) = projected.guide_action.as_ref()
            && mx >= guide_x_start
            && mx < guide_x_end
        {
            return Some(action.clone());
        }
        None
    });
    let buf = frame.buffer_mut();
    for (row, index) in (start..end).enumerate() {
        let y = body.y + row as u16;
        let projected = &projection.lines[index];
        // Fast path: when no text selection, no active search highlight, and no
        // interactive action overlays this row, render the cached `Line<'static>`
        // straight into `buf` with zero intermediate allocations.
        if selection.is_none()
            && search_query.is_empty()
            && projected.action.is_none()
            && projected.guide_action.is_none()
        {
            super::paint_line(buf, body.x, y, &projected.line, body.width);
            continue;
        }
        let mut owned_override: Option<Line<'static>> = None;
        let mut borrowed_selection: Option<Line<'_>> = None;
        if selection.is_some() {
            borrowed_selection = Some(projection.highlighted_line_borrowed(index, selection));
        }
        if let Some(action) = &projected.action {
            let active_line: &Line<'_> = borrowed_selection.as_ref().unwrap_or(&projected.line);
            let copy_block = matches!(action, crate::keymap::Action::AiCopyCodeBlock { .. });
            let copy_message = matches!(action, crate::keymap::Action::AiCopyMessage(_));
            let continue_button = matches!(action, crate::keymap::Action::AiContinueTask);
            let fold_toggle = is_fold_toggle_action(action);
            let mut inline_copy_x = None;
            let rect = if copy_block {
                Rect::new(body.right().saturating_sub(copy_width), y, copy_width, 1)
            } else if copy_message {
                let (x_offset, label_w) = inline_copy_layout(active_line, body.width);
                inline_copy_x = Some(x_offset);
                Rect::new(body.x.saturating_add(x_offset), y, label_w, 1)
            } else if continue_button {
                let label = crate::i18n::t("chat.continue_button");
                let rail_w = QUIET_RAIL.width() as u16;
                let btn_w = (label.width() as u16).min(body.width.saturating_sub(rail_w));
                Rect::new(body.x + rail_w, y, btn_w, 1)
            } else if matches!(action, crate::keymap::Action::OpenImageViewer(_)) {
                let rail_w = RAIL.width() as u16;
                if projected.image.is_none() {
                    let full = line_text(active_line);
                    let content = full
                        .strip_prefix(RAIL)
                        .or_else(|| full.strip_prefix(QUIET_RAIL))
                        .unwrap_or(full.as_str())
                        .trim_end_matches(' ');
                    let label_w = (content.width() as u16).min(body.width.saturating_sub(rail_w));
                    Rect::new(body.x + rail_w, y, label_w, 1)
                } else {
                    Rect::new(body.x + rail_w, y, body.width.saturating_sub(rail_w), 1)
                }
            } else {
                Rect::new(body.x, y, body.width, 1)
            };
            let hovered = mouse_pos
                .is_some_and(|(x, my)| rect.contains(ratatui::layout::Position::new(x, my)));
            if copy_block {
                let mut owned = borrowed_selection
                    .take()
                    .map(to_static_line)
                    .unwrap_or_else(|| projected.line.clone());
                overlay_copy_label(&mut owned, body.width, hovered);
                owned_override = Some(owned);
            } else if let Some(x_offset) = inline_copy_x {
                let mut owned = borrowed_selection
                    .take()
                    .map(to_static_line)
                    .unwrap_or_else(|| projected.line.clone());
                overlay_inline_copy_label(&mut owned, body.width, x_offset, hovered);
                owned_override = Some(owned);
            } else if continue_button && hovered {
                let mut owned = borrowed_selection
                    .take()
                    .map(to_static_line)
                    .unwrap_or_else(|| projected.line.clone());
                if let Some(span) = owned.spans.last_mut() {
                    span.style = Style::default()
                        .fg(theme::CHIP_FG)
                        .bg(theme::PRIMARY)
                        .add_modifier(Modifier::BOLD);
                }
                owned_override = Some(owned);
            } else if fold_toggle && hovered_toggle_action.as_ref() == Some(action) {
                let mut owned = borrowed_selection
                    .take()
                    .map(to_static_line)
                    .unwrap_or_else(|| projected.line.clone());
                apply_toggle_header_hover(&mut owned, body.width, action);
                owned_override = Some(owned);
            }
            app.clickable_regions.push(ClickableRegion::ActionButton {
                rect,
                action: action.clone(),
                modal: false,
            });
        }
        if let Some(guide_action) = &projected.guide_action {
            let guide_w = guide_x_end.saturating_sub(guide_x_start);
            if guide_w > 0 {
                app.clickable_regions.push(ClickableRegion::ActionButton {
                    rect: Rect::new(guide_x_start, y, guide_w, 1),
                    action: guide_action.clone(),
                    modal: false,
                });
            }
            if hovered_toggle_action.as_ref() == Some(guide_action) {
                let mut owned = owned_override
                    .take()
                    .or_else(|| borrowed_selection.take().map(to_static_line))
                    .unwrap_or_else(|| projected.line.clone());
                apply_inner_guide_hover(&mut owned, guide_action);
                owned_override = Some(owned);
            }
        }
        if !search_query.is_empty() {
            let base = owned_override
                .take()
                .or_else(|| borrowed_selection.take().map(to_static_line))
                .unwrap_or_else(|| projected.line.clone());
            let highlighted = super::highlight_line_matches(
                base,
                &search_query,
                active_match_line == Some(index),
            );
            super::paint_line(buf, body.x, y, &highlighted, body.width);
        } else if let Some(owned) = owned_override.as_ref() {
            super::paint_line(buf, body.x, y, owned, body.width);
        } else if let Some(selected_line) = borrowed_selection.as_ref() {
            super::paint_line(buf, body.x, y, selected_line, body.width);
        } else {
            super::paint_line(buf, body.x, y, &projected.line, body.width);
        }
    }
    place_history_images(frame, app, &projection.lines, body, start);
    if clamped_offset > 0 {
        render_jump_to_bottom_pill(frame, app, body);
    }
    render_scrollbar(frame, app, scrollbar, total, height, start);
}

/// Draws a floating bottom-center pill over the chat viewport whenever the
/// user has scrolled up away from the latest output. Clicking it jumps back
/// to the bottom and resumes auto-follow.
fn render_jump_to_bottom_pill(frame: &mut Frame<'_>, app: &mut App, body: Rect) {
    if body.width < 3 || body.height == 0 {
        return;
    }
    let streaming = matches!(
        app.agent().status,
        AiStatus::Waiting | AiStatus::AwaitingApproval
    );
    let primary_label = if streaming {
        crate::i18n::t("chat.scroll.jump_streaming")
    } else {
        crate::i18n::t("chat.scroll.jump_bottom")
    };
    let compact_label = crate::i18n::t("chat.scroll.jump_compact");
    let label = if primary_label.width() as u16 <= body.width {
        primary_label
    } else if compact_label.width() as u16 <= body.width {
        compact_label
    } else {
        " ↓ "
    };
    let width = label.width() as u16;
    if width == 0 || width > body.width {
        return;
    }
    let x = body.x + body.width.saturating_sub(width) / 2;
    let y = body.bottom().saturating_sub(1);
    let rect = Rect::new(x, y, width, 1);
    let hovered = app
        .mouse_position
        .is_some_and(|(mx, my)| rect.contains(ratatui::layout::Position::new(mx, my)));
    let style = if hovered {
        Style::default()
            .fg(theme::CHIP_FG)
            .bg(theme::PRIMARY)
            .add_modifier(Modifier::BOLD)
    } else if streaming {
        theme::action_chip_styles(theme::ActionTone::Primary).1
    } else {
        theme::action_chip_styles(theme::ActionTone::Neutral).1
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(Paragraph::new(label).style(style), rect);
    app.clickable_regions.push(ClickableRegion::ActionButton {
        rect,
        action: crate::keymap::Action::AiScrollBottom,
        modal: false,
    });
}

/// Places the visible rows of each image box, and notes boxes whose pixels
/// are not shown yet.
fn place_history_images(
    frame: &mut Frame<'_>,
    app: &mut App,
    lines: &ProjectedLineVec,
    body: Rect,
    start: usize,
) {
    let x = body.x + RAIL.width() as u16;
    let end = start.saturating_add(body.height as usize).min(lines.len());
    let mut index = start;
    while index < end {
        let Some(image) = lines[index].image.clone() else {
            index += 1;
            continue;
        };
        let first = index;
        // A run is the visible, consecutive rows of one box.
        while index < end
            && lines[index].image.as_ref().is_some_and(|next| {
                std::rc::Rc::ptr_eq(&next.path, &image.path)
                    && usize::from(next.row) == usize::from(image.row) + (index - first)
            })
        {
            index += 1;
        }
        let area = Rect::new(
            x,
            body.y + (first - start) as u16,
            image.size.0.min(body.right().saturating_sub(x)),
            (index - first) as u16,
        );
        let note = match app
            .inline_images
            .place(frame, &image.path, image.size, area, image.row)
        {
            crate::image_view::InlineState::Shown => None,
            crate::image_view::InlineState::Loading => {
                Some((crate::i18n::t("chat.image.loading").into(), muted()))
            }
            crate::image_view::InlineState::Failed(reason) => Some((
                crate::i18n::t("chat.image.error").replace("{reason}", &reason.to_string()),
                fg(theme::WARNING),
            )),
            crate::image_view::InlineState::Placeholder => {
                Some((crate::i18n::t("chat.image.scroll").into(), muted()))
            }
        };
        if let Some((text, style)) = note {
            frame.render_widget(
                Paragraph::new(Line::styled(
                    activity_summary(&text, area.width as usize),
                    style,
                )),
                Rect::new(area.x, area.y, area.width, 1),
            );
        }
    }
}

fn render_scrollbar(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    total: usize,
    height: usize,
    start: usize,
) {
    if total <= height || area.width == 0 || height == 0 {
        app.chat_scrollbar = None;
        return;
    }
    let bar = crate::app::ScrollbarBar {
        rect: area,
        axis: crate::theme::ScrollAxis::Vertical,
        total,
    };
    app.chat_scrollbar = Some(bar);
    let state =
        crate::app::scrollbar_state(app.mouse_position, &bar, app.chat_scrollbar_grab.is_some());
    theme::paint_scrollbar(
        frame.buffer_mut(),
        area,
        total,
        start,
        crate::theme::ScrollAxis::Vertical,
        state,
    );
}

/// Builds the wrapped chat history for a viewport `width` cells wide.
///
/// `view_height` only bounds how many inline diff rows are shown.
#[cfg(test)]
fn build_chat_lines(
    app: &App,
    width: usize,
    view_height: usize,
    placement: ChatPlacement,
) -> Vec<Line<'static>> {
    build_chat_projection(app, width, view_height, placement)
        .lines
        .iter()
        .map(|line| line.line.clone())
        .collect()
}

fn hash_str_sample(text: &str, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    let bytes = text.as_bytes();
    bytes.len().hash(hasher);
    if bytes.len() <= 96 {
        bytes.hash(hasher);
    } else {
        bytes[..32].hash(hasher);
        let mid = bytes.len() / 2;
        bytes[mid - 16..mid + 16].hash(hasher);
        bytes[bytes.len() - 32..].hash(hasher);
    }
}

fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn completed_answers_fingerprint(set: &std::collections::BTreeSet<usize>) -> (usize, u64) {
    let mut sum = 0u64;
    for &idx in set {
        sum = sum.wrapping_add(mix64(idx as u64));
    }
    (set.len(), sum)
}

fn chat_overrides_fingerprint(chat: &crate::chat_state::ChatState) -> (usize, usize, usize, u64) {
    let mut acc = 0u64;
    for (&k, &v) in &chat.turns {
        acc = acc.wrapping_add(mix64(((k as u64) << 1) | u64::from(v)));
    }
    for (&k, &v) in &chat.thoughts {
        acc = acc.wrapping_add(mix64(
            ((k as u64) << 1 | u64::from(v)).wrapping_add(0x1_0000_0000),
        ));
    }
    for (&k, &v) in &chat.groups {
        acc = acc.wrapping_add(mix64(
            ((k as u64) << 1 | u64::from(v)).wrapping_add(0x2_0000_0000),
        ));
    }
    (
        chat.turns.len(),
        chat.thoughts.len(),
        chat.groups.len(),
        acc,
    )
}

/// O(1) projection key for the entire chat transcript.
///
/// Relies on `messages_revision` (bumped automatically by every mutation to
/// `messages`) instead of scanning and hashing hundreds of historical messages
/// on every scroll tick, inspecting only the trailing active turn when live.
fn full_projection_key(app: &App, width: usize, placement: ChatPlacement) -> Option<u64> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let agent = app.agent();
    // Only `push_pending_diff` depends on `view_height` and `pending_change_diffs`,
    // and only when the selected agent itself is awaiting change approval.
    if agent.status == AiStatus::AwaitingApproval && app.has_agent_change_prompt() {
        return None;
    }
    let messages = agent.messages();
    let mut hasher = DefaultHasher::new();
    agent.id.hash(&mut hasher);
    width.hash(&mut hasher);
    std::mem::discriminant(&placement).hash(&mut hasher);
    agent.selection_warning().hash(&mut hasher);
    if let Some(prompt) = agent.pending_acp_permission.as_ref() {
        1u8.hash(&mut hasher);
        prompt.selected.hash(&mut hasher);
        prompt.options.len().hash(&mut hasher);
        for option in &prompt.options {
            option.display_label().hash(&mut hasher);
        }
    } else {
        0u8.hash(&mut hasher);
    }
    if messages.is_empty() {
        agent.effective_is_connected().hash(&mut hasher);
        agent.backend_selected.hash(&mut hasher);
        std::mem::discriminant(&agent.backend_kind()).hash(&mut hasher);
        crate::llm::is_configured().hash(&mut hasher);
    }
    std::mem::discriminant(&agent.status).hash(&mut hasher);
    agent.activity_details_expanded.hash(&mut hasher);
    agent.chat.revision.hash(&mut hasher);
    agent.chat.messages_revision.hash(&mut hasher);
    chat_overrides_fingerprint(&agent.chat).hash(&mut hasher);
    agent.task_interrupted().hash(&mut hasher);
    agent.last_finish_reason.hash(&mut hasher);
    agent.turn_cancelled().hash(&mut hasher);
    agent.tool_status.hash(&mut hasher);
    app.inline_images.has_pixels().hash(&mut hasher);
    app.inline_images.font_size().hash(&mut hasher);
    app.project.root_dir.hash(&mut hasher);
    cached_today().hash(&mut hasher);
    completed_answers_fingerprint(&agent.completed_answers).hash(&mut hasher);
    messages.len().hash(&mut hasher);

    let now = std::time::Instant::now();
    let mut has_animated_tool = false;
    let mut has_live_thought = false;
    let mut live_thought_text: &str = "";
    let active_status = matches!(agent.status, AiStatus::Waiting | AiStatus::AwaitingApproval);
    if active_status {
        // Inspect ONLY the trailing active turn (typically 1-5 messages) rather
        // than scanning the entire historical conversation.
        let tail_start = messages
            .iter()
            .rposition(|message| message.role == AiRole::User)
            .map_or(0, |lu| lu + 1);
        let tail = &messages[tail_start..];
        for (offset, msg) in tail.iter().enumerate() {
            let idx = tail_start + offset;
            if let Some(calls) = &msg.tool_calls {
                for call in calls {
                    let has_result = tail.iter().any(|m| {
                        matches!(m.role, AiRole::Tool)
                            && m.tool_call_id.as_deref() == Some(call.id.as_str())
                    });
                    if !has_result {
                        has_animated_tool = true;
                        break;
                    }
                }
            }
            if msg.source.as_deref() == Some("acp_activity")
                && matches!(
                    msg.reasoning_content.as_deref(),
                    Some("in_progress" | "pending")
                )
            {
                has_animated_tool = true;
            }
            if agent.status == AiStatus::Waiting
                && msg.source.as_deref() == Some("acp_reasoning")
                && idx + 1 == messages.len()
            {
                has_live_thought = true;
                live_thought_text = msg.reasoning_content.as_deref().unwrap_or_default();
            }
        }
    }
    let partial = agent.partial_response();
    hash_str_sample(partial, &mut hasher);
    let partial_reasoning = agent.effective_partial_reasoning();
    hash_str_sample(partial_reasoning, &mut hasher);
    if has_animated_tool {
        tool_spinner_frame().hash(&mut hasher);
    }
    if partial.is_empty() && (has_live_thought || !partial_reasoning.is_empty()) {
        let text = if !partial_reasoning.is_empty() {
            partial_reasoning
        } else {
            live_thought_text
        };
        let progress = live_stream_metrics(&agent.chat.reasoning_rate, text, now);
        progress.tokens.hash(&mut hasher);
        progress.speed.hash(&mut hasher);
    }
    if active_status && !partial.is_empty() {
        let progress = live_stream_metrics(&agent.chat.reply_rate, partial, now);
        progress.tokens.hash(&mut hasher);
        progress.speed.hash(&mut hasher);
    }
    if agent.status == AiStatus::Waiting
        && partial.is_empty()
        && !has_live_thought
        && partial_reasoning.is_empty()
        && !has_animated_tool
    {
        let show_waiting = agent
            .tool_status
            .as_deref()
            .map(str::trim)
            .is_some_and(|t| !t.is_empty() && t != "Teshi is thinking...")
            || agent
                .chat
                .last_activity
                .is_some_and(|time| time.elapsed() >= std::time::Duration::from_millis(350));
        show_waiting.hash(&mut hasher);
        if show_waiting {
            thinking_pulse_frame().hash(&mut hasher);
        }
    }
    Some(hasher.finish())
}

/// Key for the cached immutable historical message prefix (excludes live
/// streaming `partial_response` and `partial_reasoning` so streaming tokens
/// reuse all historical rows in O(1), whether the active turn is folded or not).
fn history_projection_key(
    app: &App,
    width: usize,
    placement: ChatPlacement,
    today: chrono::NaiveDate,
) -> Option<u64> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let agent = app.agent();
    let messages = agent.messages();
    let active_status = matches!(agent.status, AiStatus::Waiting | AiStatus::AwaitingApproval);
    if active_status {
        let last_user = messages
            .iter()
            .rposition(|message| message.role == AiRole::User);
        // Check if any trailing message in the live turn is animated or live reasoning.
        let tail_start = last_user.map_or(0, |lu| lu + 1);
        let tail = &messages[tail_start..];
        for (offset, msg) in tail.iter().enumerate() {
            if msg.source.as_deref() == Some("acp_activity")
                && matches!(
                    msg.reasoning_content.as_deref(),
                    Some("in_progress" | "pending")
                )
            {
                return None;
            }
            if agent.status == AiStatus::Waiting
                && msg.source.as_deref() == Some("acp_reasoning")
                && tail_start + offset + 1 == messages.len()
            {
                return None;
            }
            if let Some(calls) = &msg.tool_calls
                && calls.iter().any(|call| {
                    !tail.iter().any(|m| {
                        matches!(m.role, AiRole::Tool)
                            && m.tool_call_id.as_deref() == Some(call.id.as_str())
                    })
                })
            {
                return None;
            }
        }
    }
    let mut hasher = DefaultHasher::new();
    agent.id.hash(&mut hasher);
    width.hash(&mut hasher);
    std::mem::discriminant(&placement).hash(&mut hasher);
    agent.selection_warning().hash(&mut hasher);
    if messages.is_empty() {
        agent.effective_is_connected().hash(&mut hasher);
        agent.backend_selected.hash(&mut hasher);
        std::mem::discriminant(&agent.backend_kind()).hash(&mut hasher);
        crate::llm::is_configured().hash(&mut hasher);
    }
    std::mem::discriminant(&agent.status).hash(&mut hasher);
    agent.activity_details_expanded.hash(&mut hasher);
    agent.chat.messages_revision.hash(&mut hasher);
    chat_overrides_fingerprint(&agent.chat).hash(&mut hasher);
    app.inline_images.has_pixels().hash(&mut hasher);
    app.inline_images.font_size().hash(&mut hasher);
    app.project.root_dir.hash(&mut hasher);
    today.hash(&mut hasher);
    completed_answers_fingerprint(&agent.completed_answers).hash(&mut hasher);
    messages.len().hash(&mut hasher);
    // Include whether a live turn has any partial output (affects whether
    // `active_turn_start` emits an expanded header right after the user msg).
    let has_any_partial =
        !agent.partial_response().is_empty() || !agent.effective_partial_reasoning().is_empty();
    has_any_partial.hash(&mut hasher);
    Some(hasher.finish())
}

fn turn_process_summary(messages: &[AiChatMessage], turn: &crate::chat_state::Turn) -> String {
    if messages[turn.start].source.as_deref() == Some("compacted") {
        return crate::i18n::t("chat.activity").into();
    }
    let summary = crate::chat_state::process_summary(&messages[turn.start + 1..turn.end]);
    if summary == "Activity" {
        crate::i18n::t("chat.activity").into()
    } else {
        summary
    }
}

fn is_fold_toggle_action(action: &crate::keymap::Action) -> bool {
    matches!(
        action,
        crate::keymap::Action::AiToggleTurn(_)
            | crate::keymap::Action::AiToggleThought(_)
            | crate::keymap::Action::AiToggleTools(_)
    )
}

fn toggle_accent_color(action: &crate::keymap::Action) -> ratatui::style::Color {
    match action {
        crate::keymap::Action::AiToggleTools(_) => theme::WARNING,
        _ => theme::PRIMARY,
    }
}

fn apply_toggle_header_hover(
    line: &mut Line<'static>,
    body_width: u16,
    action: &crate::keymap::Action,
) {
    let accent = toggle_accent_color(action);
    let skip_rail = usize::from(
        line.spans
            .first()
            .is_some_and(|span| span.content == QUIET_RAIL || span.content == RAIL),
    );
    for (idx, span) in line.spans.iter_mut().enumerate().skip(skip_rail) {
        span.style = span.style.bg(theme::HOVER_BG);
        if idx == skip_rail && (span.content.starts_with('▸') || span.content.starts_with('▾'))
        {
            span.style = span.style.fg(accent);
        }
    }
    let current_w = line.width();
    let target_w = usize::from(body_width);
    if current_w < target_w {
        line.spans.push(Span::styled(
            " ".repeat(target_w - current_w),
            Style::default().bg(theme::HOVER_BG),
        ));
    }
}

fn apply_inner_guide_hover(line: &mut Line<'static>, action: &crate::keymap::Action) {
    if let Some(guide) = line.spans.get_mut(1)
        && guide.content == INNER_GUIDE
    {
        guide.style = fg(toggle_accent_color(action));
    }
}

fn is_foldable_process_item(msg: &AiChatMessage) -> bool {
    matches!(
        msg.source.as_deref(),
        Some("acp_activity" | "acp_reasoning")
    )
}

fn push_turn_header(
    out: &mut Vec<std::rc::Rc<ChatProjectedLine>>,
    expanded: bool,
    summary: &str,
    turn_start: usize,
    width: usize,
) {
    let arrow = if expanded { "▾ " } else { "▸ " };
    let mut spans = vec![Span::styled(QUIET_RAIL, fg(theme::BORDER))];
    spans.extend(fit_activity_header_spans(
        arrow,
        summary,
        None,
        rail_body_width(width) as usize,
        muted(),
    ));
    out.push(std::rc::Rc::new(ChatProjectedLine {
        line: Line::from(spans),
        source: None,
        action: Some(crate::keymap::Action::AiToggleTurn(turn_start)),
        guide_action: None,
        image: None,
    }));
    append_blank(out);
}

fn build_chat_projection(
    app: &App,
    width: usize,
    view_height: usize,
    placement: ChatPlacement,
) -> std::rc::Rc<ChatProjection> {
    let full_key = full_projection_key(app, width, placement);
    if let Some(key) = full_key {
        let mut cache = app.chat_layout_cache.borrow_mut();
        let msg_len = app.agent().messages().len();
        if cache.entries.len() > msg_len || cache.activities.len() > msg_len {
            cache.entries.retain(|index, _| *index < msg_len);
            cache.activities.retain(|index, _| *index < msg_len);
        }
        if let Some((cached_key, cached_proj)) = &cache.full
            && *cached_key == key
        {
            return std::rc::Rc::clone(cached_proj);
        }
    }
    let today = cached_today();
    let agent = app.agent();
    let messages = agent.messages();
    let now = std::time::Instant::now();
    let mut cache = app.chat_layout_cache.borrow_mut();
    let context = ChatLayoutContext {
        agent_id: agent.id,
        width,
        activity_details_expanded: agent.activity_details_expanded,
        has_pixels: app.inline_images.has_pixels(),
        font_size: app.inline_images.font_size(),
        root_dir: app.project.root_dir.clone(),
        today: Some(today),
    };
    if cache.context != context {
        cache.entries.clear();
        cache.activities.clear();
        cache.history = None;
        cache.partial = None;
        cache.context = context;
    }
    cache.entries.retain(|index, _| *index < messages.len());
    cache.activities.retain(|index, _| *index < messages.len());

    let hist_key = history_projection_key(app, width, placement, today);
    let (
        history_lines,
        history_blocks,
        user_anchors,
        active_turn_start,
        active_turn_folded,
        latest_turn_folded,
        active_header_emitted,
    ) = if let Some(hkey) = hist_key
        && let Some(cached_hist) = cache.history.as_ref()
        && cached_hist.key == hkey
    {
        (
            std::rc::Rc::clone(&cached_hist.lines),
            std::rc::Rc::clone(&cached_hist.blocks),
            std::rc::Rc::clone(&cached_hist.user_anchors),
            cached_hist.active_turn_start,
            cached_hist.active_turn_folded,
            cached_hist.latest_turn_folded,
            cached_hist.active_header_emitted,
        )
    } else {
        let mut out: Vec<std::rc::Rc<ChatProjectedLine>> = Vec::new();
        let mut blocks = Vec::new();
        let mut user_anchors = Vec::new();

        if let Some(warning) = agent.selection_warning() {
            append_unselectable(
                &mut out,
                wrap_line_to_width(Line::styled(warning.to_owned(), fg(theme::WARNING)), width),
            );
            append_blank(&mut out);
        }

        if messages.is_empty() {
            let greeting = match placement {
                ChatPlacement::Tab => crate::i18n::t("chat.greeting"),
                ChatPlacement::Embedded => crate::i18n::t("chat.greeting.embedded"),
            };
            append_unselectable(
                &mut out,
                wrap_line_to_width(Line::styled(greeting, muted()), width),
            );
            append_blank(&mut out);
            if !agent.effective_is_connected() {
                let hint = if agent.backend_selected {
                    crate::i18n::t("chat.hint.preselected")
                } else {
                    crate::i18n::t("chat.hint.no_agent")
                };
                append_unselectable(
                    &mut out,
                    wrap_line_to_width(Line::styled(hint, muted()), width),
                );
                append_blank(&mut out);
            }
            if agent.backend_kind() == teshi_agent::backend::AgentBackendKind::Native
                && !crate::llm::is_configured()
            {
                let note = crate::i18n::t("chat.hint.auth");
                append_unselectable(
                    &mut out,
                    wrap_line_to_width(Line::styled(note, fg(theme::WARNING)), width),
                );
            }
        }

        let completed: Vec<usize> = agent
            .completed_answers
            .iter()
            .copied()
            .filter(|index| {
                messages
                    .get(*index)
                    .is_some_and(|message| message.role == AiRole::Assistant)
            })
            .collect();
        let last_user = messages
            .iter()
            .rposition(|message| message.role == AiRole::User);
        let mut tool_results: std::collections::HashMap<&str, bool> =
            std::collections::HashMap::new();
        for msg in messages {
            if matches!(msg.role, AiRole::Tool)
                && let Some(id) = msg.tool_call_id.as_deref()
            {
                tool_results
                    .entry(id)
                    .or_insert_with(|| msg.content.starts_with("Error:"));
            }
        }
        let turns = crate::chat_state::turns(messages);
        let active_turn_start = turns
            .last()
            .filter(|turn| {
                agent.is_live_chat_turn(turn)
                    && (turn.start + 1 < messages.len()
                        || !agent.effective_partial_reasoning().is_empty()
                        || !agent.partial_response().is_empty())
            })
            .map(|turn| turn.start);
        let active_turn_expanded = active_turn_start.is_some_and(|start| {
            agent
                .chat
                .turns
                .get(&start)
                .copied()
                .unwrap_or(agent.activity_details_expanded)
        });
        let active_turn_folded = active_turn_start.is_some() && !active_turn_expanded;
        let mut latest_turn_folded = active_turn_folded;
        let mut active_header_emitted = false;
        let mut turn_index = 0;
        let mut folded_answer = None;
        let mut message_index = 0;
        while let Some(msg) = messages.get(message_index) {
            while turns
                .get(turn_index)
                .is_some_and(|turn| message_index >= turn.end)
            {
                turn_index += 1;
            }
            if let Some(turn) = turns.get(turn_index)
                && Some(turn.start) == active_turn_start
                && message_index == turn.start + 1
            {
                if active_turn_folded {
                    break;
                }
                let summary = turn_process_summary(messages, turn);
                push_turn_header(&mut out, true, &summary, turn.start, width);
                active_header_emitted = true;
            }
            if let Some(turn) = turns.get(turn_index)
                && Some(turn.start) != active_turn_start
                && message_index == turn.start + 1
                && let Some(resume) = turn.fold_resume(messages)
            {
                let expanded = agent
                    .chat
                    .turns
                    .get(&turn.start)
                    .copied()
                    .unwrap_or(agent.activity_details_expanded);
                let summary = turn_process_summary(messages, turn);
                push_turn_header(&mut out, expanded, &summary, turn.start, width);
                if !expanded {
                    if turn_index + 1 == turns.len() {
                        latest_turn_folded = true;
                    }
                    match resume {
                        crate::chat_state::TurnFoldResume::Answer(answer) => {
                            message_index = answer;
                            folded_answer = Some(answer);
                            if answer > turn.start + 1 {
                                continue;
                            }
                        }
                        crate::chat_state::TurnFoldResume::End(end) => {
                            message_index = end;
                            continue;
                        }
                    }
                }
            }
            if msg.source.as_deref() == Some("acp_activity") {
                let group_end = messages[message_index..]
                    .iter()
                    .take_while(|message| message.source.as_deref() == Some("acp_activity"))
                    .count()
                    + message_index;
                let group: Vec<&AiChatMessage> =
                    messages[message_index..group_end].iter().collect();
                let active = matches!(agent.status, AiStatus::Waiting | AiStatus::AwaitingApproval)
                    && last_user.is_none_or(|index| index < group_end);
                let animated = active
                    && group
                        .iter()
                        .any(|message| message.reasoning_content.as_deref() == Some("in_progress"));
                let group_expanded = agent
                    .chat
                    .groups
                    .get(&message_index)
                    .copied()
                    .unwrap_or(agent.activity_details_expanded);
                let animation = if animated { tool_spinner_frame() } else { "" };
                let next_is_fold_row = messages
                    .get(group_end)
                    .is_some_and(is_foldable_process_item);
                if let Some((
                    previous,
                    previous_active,
                    previous_expanded,
                    previous_animation,
                    projection,
                )) = cache.activities.get(&message_index)
                    && *previous_active == active
                    && *previous_expanded == group_expanded
                    && previous_animation == animation
                    && previous.len() == group.len()
                    && previous
                        .iter()
                        .zip(&group)
                        .all(|((content, status, details), message)| {
                            content == &message.content
                                && status == &message.reasoning_content
                                && details == &message.activity
                        })
                {
                    out.extend(projection.lines.iter().cloned());
                    blocks.extend(projection.blocks.iter().cloned());
                    if group_expanded || !next_is_fold_row {
                        append_blank(&mut out);
                    }
                    message_index = group_end;
                    continue;
                }
                let line_start = out.len();
                let block_start = blocks.len();
                let mut chunk = Vec::new();
                push_activity_group(
                    &mut chunk,
                    &group,
                    width,
                    group_expanded,
                    active,
                    Some(app.project.root_dir.as_path()),
                );
                let source = group
                    .iter()
                    .map(|message| plain_markdown_text(&message.content))
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let mut rows = chunk.into_iter();
                if let Some(header) = rows.next() {
                    out.push(std::rc::Rc::new(ChatProjectedLine {
                        line: header,
                        source: None,
                        action: Some(crate::keymap::Action::AiToggleTools(message_index)),
                        guide_action: None,
                        image: None,
                    }));
                }
                append_selectable_chunk(
                    &mut out,
                    &mut blocks,
                    rows.collect(),
                    message_index,
                    source,
                );
                if group_expanded {
                    for row in out[line_start + 1..].iter_mut() {
                        if starts_with_inner_guide(&row.line) {
                            std::rc::Rc::make_mut(row).guide_action =
                                Some(crate::keymap::Action::AiToggleTools(message_index));
                        }
                    }
                }
                cache.activities.insert(
                    message_index,
                    (
                        group
                            .iter()
                            .map(|message| {
                                (
                                    message.content.clone(),
                                    message.reasoning_content.clone(),
                                    message.activity.clone(),
                                )
                            })
                            .collect(),
                        active,
                        group_expanded,
                        animation.to_owned(),
                        ChatChunkProjection {
                            lines: out[line_start..].to_vec(),
                            blocks: blocks[block_start..].to_vec(),
                        },
                    ),
                );
                if group_expanded || !next_is_fold_row {
                    append_blank(&mut out);
                }
                message_index = group_end;
                continue;
            }
            let live_thought = agent.status == AiStatus::Waiting
                && msg.source.as_deref() == Some("acp_reasoning")
                && message_index + 1 == messages.len();
            let entry_expanded = agent
                .chat
                .thoughts
                .get(&message_index)
                .copied()
                .unwrap_or(agent.activity_details_expanded);
            let entry_show_reasoning = folded_answer != Some(message_index);
            let entry_completed = completed.contains(&message_index);
            let tool_outcomes: Option<Vec<bool>> = match msg.tool_calls.as_ref() {
                None => Some(Vec::new()),
                Some(calls) if calls.is_empty() => Some(Vec::new()),
                Some(calls) => calls
                    .iter()
                    .map(|tc| tool_results.get(tc.id.as_str()).copied())
                    .collect(),
            };
            let line_start = out.len();
            if msg.role == AiRole::User
                && !matches!(
                    msg.source.as_deref(),
                    Some("compacted" | "browser_visual_observation")
                )
                && !msg.content.trim().is_empty()
            {
                let preview = shown_content(msg, &app.project.root_dir).into_owned();
                user_anchors.push(UserMessageAnchor {
                    line_index: line_start,
                    preview,
                    timestamp: format_message_timestamp(msg.timestamp_ms, today),
                });
            }
            let is_collapsed_thought =
                msg.source.as_deref() == Some("acp_reasoning") && !entry_expanded;
            let next_is_fold_row = messages
                .get(message_index + 1)
                .is_some_and(is_foldable_process_item);
            let cacheable = !live_thought && tool_outcomes.is_some();
            if cacheable
                && let Some(outcomes) = tool_outcomes.as_deref()
                && let Some(cached) = cache.entries.get(&message_index)
                && cached.expanded == entry_expanded
                && cached.show_reasoning == entry_show_reasoning
                && cached.completed == entry_completed
                && cached.tool_outcomes.as_slice() == outcomes
                && cached.message.role == msg.role
                && cached.message.content == msg.content
                && cached.message.source == msg.source
                && cached.message.reasoning_content == msg.reasoning_content
                && cached.message.tool_call_id == msg.tool_call_id
                && cached.message.timestamp_ms == msg.timestamp_ms
                && tool_calls_equal(cached.message.tool_calls.as_ref(), msg.tool_calls.as_ref())
            {
                out.extend(cached.projection.lines.iter().cloned());
                blocks.extend(cached.projection.blocks.iter().cloned());
                if !is_collapsed_thought || !next_is_fold_row {
                    append_blank(&mut out);
                }
                message_index += 1;
                continue;
            }
            let block_start = blocks.len();
            let mut chunk = Vec::new();
            let (header_copy_row, copy_rows) = match msg.role {
                AiRole::Tool => {
                    push_tool_result(&mut chunk, msg, width);
                    (None, Vec::new())
                }
                AiRole::User | AiRole::Assistant => push_message(
                    &mut chunk,
                    app,
                    msg,
                    width,
                    today,
                    MessageDisplay {
                        expanded: entry_expanded,
                        show_reasoning: entry_show_reasoning,
                        live: live_thought.then(|| {
                            live_stream_metrics(
                                &agent.chat.reasoning_rate,
                                msg.reasoning_content.as_deref().unwrap_or_default(),
                                now,
                            )
                        }),
                        completed: entry_completed,
                    },
                    &tool_results,
                ),
            };
            let block_text = if live_thought && !entry_expanded {
                String::new()
            } else {
                block_text_for_message(msg, &app.project.root_dir, width)
            };
            let has_thought_header = entry_show_reasoning
                && (msg.source.as_deref() == Some("acp_reasoning")
                    || msg
                        .reasoning_content
                        .as_ref()
                        .is_some_and(|s| !s.is_empty()))
                && msg.source.as_deref() != Some("acp_activity");
            let mut chunk_rows = chunk.into_iter();
            if has_thought_header && let Some(header) = chunk_rows.next() {
                out.push(std::rc::Rc::new(ChatProjectedLine {
                    line: header,
                    source: None,
                    action: Some(crate::keymap::Action::AiToggleThought(message_index)),
                    guide_action: None,
                    image: None,
                }));
            }
            append_selectable_chunk(
                &mut out,
                &mut blocks,
                chunk_rows.collect(),
                message_index,
                block_text,
            );
            if let Some(header_row) = header_copy_row
                && let Some(line) = out.get_mut(line_start + header_row)
            {
                std::rc::Rc::make_mut(line).action =
                    Some(crate::keymap::Action::AiCopyMessage(message_index));
            }
            for (row, block_index) in copy_rows {
                if let Some(line) = out.get_mut(line_start + row) {
                    std::rc::Rc::make_mut(line).action =
                        Some(crate::keymap::Action::AiCopyCodeBlock {
                            message_index,
                            block_index,
                        });
                }
            }
            if shows_transcript_images(msg) {
                append_message_images(&mut out, app, &msg.content, width, msg.role);
            }
            if has_thought_header && entry_expanded {
                for body_row in out[line_start + 1..].iter_mut() {
                    if starts_with_inner_guide(&body_row.line) {
                        std::rc::Rc::make_mut(body_row).guide_action =
                            Some(crate::keymap::Action::AiToggleThought(message_index));
                    } else {
                        break;
                    }
                }
            }
            if let Some(tool_outcomes) = tool_outcomes
                && cacheable
            {
                cache.entries.insert(
                    message_index,
                    CachedMessageEntry {
                        message: msg.clone(),
                        expanded: entry_expanded,
                        show_reasoning: entry_show_reasoning,
                        completed: entry_completed,
                        tool_outcomes,
                        projection: ChatChunkProjection {
                            lines: out[line_start..].to_vec(),
                            blocks: blocks[block_start..].to_vec(),
                        },
                    },
                );
            } else {
                cache.entries.remove(&message_index);
            }
            if !is_collapsed_thought || !next_is_fold_row {
                append_blank(&mut out);
            }
            message_index += 1;
        }

        carry_rail_through_gaps(&mut out);
        let lines_rc = std::rc::Rc::new(out);
        let blocks_rc = std::rc::Rc::new(blocks);
        let anchors_rc = std::rc::Rc::new(user_anchors);
        cache.history = hist_key.map(|key| CachedHistory {
            key,
            lines: std::rc::Rc::clone(&lines_rc),
            blocks: std::rc::Rc::clone(&blocks_rc),
            user_anchors: std::rc::Rc::clone(&anchors_rc),
            active_turn_start,
            active_turn_folded,
            latest_turn_folded,
            active_header_emitted,
        });
        (
            lines_rc,
            blocks_rc,
            anchors_rc,
            active_turn_start,
            active_turn_folded,
            latest_turn_folded,
            active_header_emitted,
        )
    };

    // Build ONLY the live tail (active turn live process line, pending diff,
    // partial reasoning, incremental partial response, waiting indicator,
    // permission prompt, continue button).
    let mut tail_pre: Vec<std::rc::Rc<ChatProjectedLine>> = Vec::new();
    let mut tail_post: Vec<std::rc::Rc<ChatProjectedLine>> = Vec::new();
    let mut tail_blocks: Vec<ChatBlock> = Vec::new();

    if let Some(start) = active_turn_start {
        if active_turn_folded {
            let mut tail_tool_results: std::collections::HashMap<&str, bool> =
                std::collections::HashMap::new();
            for msg in &messages[start + 1..] {
                if matches!(msg.role, AiRole::Tool)
                    && let Some(id) = msg.tool_call_id.as_deref()
                {
                    tail_tool_results
                        .entry(id)
                        .or_insert_with(|| msg.content.starts_with("Error:"));
                }
            }
            let line = build_live_process_line(
                agent,
                &messages[start + 1..],
                &tail_tool_results,
                width,
                now,
                Some(app.project.root_dir.as_path()),
            );
            tail_pre.push(std::rc::Rc::new(ChatProjectedLine {
                line,
                source: None,
                action: Some(crate::keymap::Action::AiToggleTurn(start)),
                guide_action: None,
                image: None,
            }));
            append_blank(&mut tail_pre);
        } else if !active_header_emitted {
            let turn = crate::chat_state::Turn {
                start,
                end: messages.len(),
                answer: None,
            };
            let summary = turn_process_summary(messages, &turn);
            push_turn_header(&mut tail_pre, true, &summary, start, width);
        }
    }

    let mut pending = Vec::new();
    push_pending_diff(&mut pending, app, width, view_height);
    append_unselectable(&mut tail_pre, pending);

    if !latest_turn_folded && !agent.effective_partial_reasoning().is_empty() {
        let mut reasoning = Vec::new();
        let live = agent.partial_response().is_empty().then(|| {
            live_stream_metrics(
                &agent.chat.reasoning_rate,
                agent.effective_partial_reasoning(),
                now,
            )
        });
        let reasoning_expanded = agent
            .chat
            .thoughts
            .get(&usize::MAX)
            .copied()
            .unwrap_or(agent.activity_details_expanded);
        push_thinking_state(
            &mut reasoning,
            agent.effective_partial_reasoning(),
            width,
            reasoning_expanded,
            live,
        );
        let first = tail_pre.len();
        append_unselectable(&mut tail_pre, reasoning);
        if let Some(row) = tail_pre.get_mut(first) {
            std::rc::Rc::make_mut(row).action =
                Some(crate::keymap::Action::AiToggleThought(usize::MAX));
            if reasoning_expanded {
                for body_row in tail_pre[first + 1..].iter_mut() {
                    if starts_with_inner_guide(&body_row.line) {
                        std::rc::Rc::make_mut(body_row).guide_action =
                            Some(crate::keymap::Action::AiToggleThought(usize::MAX));
                    }
                }
            }
        }
        if agent.partial_response().is_empty() || reasoning_expanded {
            append_blank(&mut tail_pre);
        }
    }

    let mut partial_stable_lines: Option<std::rc::Rc<Vec<std::rc::Rc<ChatProjectedLine>>>> = None;
    if !latest_turn_folded && !agent.partial_response().is_empty() {
        let partial = agent.partial_response();
        let is_waiting = agent.status == AiStatus::Waiting;
        let full_hash = {
            use std::hash::Hasher;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            hash_str_sample(partial, &mut h);
            h.finish()
        };
        let exact_hit = cache.partial.as_ref().is_some_and(|cached| {
            cached.agent_id == agent.id
                && cached.width == width
                && cached.full_len == partial.len()
                && cached.full_hash == full_hash
                && cached.waiting == is_waiting
        });
        if exact_hit && let Some(cached) = cache.partial.as_ref() {
            if !cached.stable_lines.is_empty() {
                partial_stable_lines = Some(std::rc::Rc::clone(&cached.stable_lines));
            }
            tail_post.extend(cached.suffix_lines.iter().cloned());
            tail_blocks.push(cached.block.clone());
        } else {
            // Drop any stale full-projection `Rc` before mutating `cache.partial`
            // so `Rc::make_mut(&mut state.stable_lines)` stays O(1) in-place.
            cache.full = None;
            let body_w = rail_body_width(width);
            let fresh_partial = || CachedPartial {
                agent_id: agent.id,
                width,
                mode: PartialStreamMode::TopLevel,
                stable_bytes: 0,
                stable_sample_hash: 0,
                stable_lines: std::rc::Rc::new(Vec::new()),
                stable_plain: String::new(),
                stable_plain_chars: 0,
                full_len: 0,
                full_hash: 0,
                waiting: is_waiting,
                suffix_lines: Vec::new(),
                block: ChatBlock {
                    key: usize::MAX,
                    text: std::rc::Rc::new(String::new()),
                },
            };
            // Reuse previously finalized prefix when `&partial[..stable_bytes]` is unchanged.
            let mut state = cache
                .partial
                .take()
                .filter(|cached| {
                    if cached.agent_id != agent.id
                        || cached.width != width
                        || cached.stable_bytes == 0
                        || partial.len() < cached.stable_bytes
                        || !partial.is_char_boundary(cached.stable_bytes)
                    {
                        return false;
                    }
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    hash_str_sample(&partial[..cached.stable_bytes], &mut h);
                    std::hash::Hasher::finish(&h) == cached.stable_sample_hash
                })
                .unwrap_or_else(fresh_partial);

            // If a plain-paragraph prefix suddenly encounters Markdown syntax
            // or a newline, fall back cleanly to full Markdown rendering.
            if state.mode == PartialStreamMode::PlainParagraph
                && !is_plain_streaming_paragraph(&partial[state.stable_bytes..], false)
            {
                state = fresh_partial();
            }

            // 1. Inside an open fenced code block: stream finalized `\n`-terminated
            // code lines incrementally in O(delta) time.
            if let PartialStreamMode::OpenFence(fence_byte, fence_len) = state.mode {
                let slice = &partial[state.stable_bytes..];
                let surface = Style::default().bg(theme::BLOCK_BG);
                let code_style = surface.fg(theme::FG);
                let mut offset = state.stable_bytes;
                let mut closed = false;
                let mut box_abort = false;
                let mut new_code_lines: Vec<Line<'static>> = Vec::new();
                let mut new_plain = String::new();
                for raw_line in slice.split_inclusive('\n') {
                    if !raw_line.ends_with('\n') {
                        break;
                    }
                    let line = raw_line
                        .strip_suffix('\n')
                        .unwrap_or(raw_line)
                        .strip_suffix('\r')
                        .unwrap_or(raw_line);
                    let trimmed = line.trim_start();
                    let count = trimmed.bytes().take_while(|&b| b == fence_byte).count();
                    if count >= fence_len {
                        offset += raw_line.len();
                        closed = true;
                        break;
                    }
                    if is_box_diagram_line(line) {
                        box_abort = true;
                        break;
                    }
                    new_code_lines.push(markdown_code_surface_line(
                        vec![
                            Span::styled("  ", surface),
                            Span::styled(line.to_owned(), code_style),
                        ],
                        body_w as usize,
                    ));
                    if !new_plain.is_empty() {
                        new_plain.push('\n');
                    }
                    new_plain.push_str(line);
                    offset += raw_line.len();
                }
                if box_abort {
                    state = fresh_partial();
                } else if offset > state.stable_bytes {
                    if closed {
                        new_code_lines.push(markdown_code_surface_line(
                            vec![Span::styled("  ", surface)],
                            body_w as usize,
                        ));
                    }
                    let mut chunk = Vec::new();
                    push_railed(&mut chunk, new_code_lines, RailKind::Guide, width);
                    let base_offset = if !state.stable_plain.is_empty() && !new_plain.is_empty() {
                        state.stable_plain.push('\n');
                        state.stable_plain_chars += 1;
                        state.stable_plain_chars
                    } else {
                        state.stable_plain_chars
                    };
                    let stable_vec = std::rc::Rc::make_mut(&mut state.stable_lines);
                    append_selectable_lines_with_offset(
                        stable_vec,
                        chunk,
                        usize::MAX,
                        &new_plain,
                        base_offset,
                    );
                    state.stable_plain_chars += new_plain.chars().count();
                    state.stable_plain.push_str(&new_plain);
                    state.stable_bytes = offset;
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    hash_str_sample(&partial[..offset], &mut h);
                    state.stable_sample_hash = std::hash::Hasher::finish(&h);
                    if closed {
                        state.mode = PartialStreamMode::TopLevel;
                    }
                }
            }

            // 2. Top-level Markdown block boundary advancement + entering open code fences.
            if state.mode == PartialStreamMode::TopLevel {
                let safe_split = find_safe_markdown_split(partial, state.stable_bytes);
                if safe_split > state.stable_bytes {
                    let newly_stable = &partial[state.stable_bytes..safe_split];
                    let md_lines = render_markdown_width(newly_stable, body_w);
                    if !md_lines.is_empty() {
                        let new_plain = rendered_markdown_plain_text(&md_lines);
                        let mut body = Vec::with_capacity(md_lines.len() + 1);
                        let had_stable_lines = !state.stable_lines.is_empty();
                        if !had_stable_lines {
                            body.push(role_header(
                                AiRole::Assistant,
                                Some("agent_progress"),
                                false,
                                None,
                            ));
                        } else {
                            body.push(Line::default());
                        }
                        body.extend(md_lines);
                        let mut chunk = Vec::new();
                        push_railed(&mut chunk, body, RailKind::Guide, width);

                        let base_offset = if !state.stable_plain.is_empty() && !new_plain.is_empty()
                        {
                            state.stable_plain.push_str("\n\n");
                            state.stable_plain_chars += 2;
                            state.stable_plain_chars
                        } else {
                            state.stable_plain_chars
                        };
                        let stable_vec = std::rc::Rc::make_mut(&mut state.stable_lines);
                        append_selectable_lines_with_offset(
                            stable_vec,
                            chunk,
                            usize::MAX,
                            &new_plain,
                            base_offset,
                        );
                        state.stable_plain_chars += new_plain.chars().count();
                        state.stable_plain.push_str(&new_plain);
                    }
                    state.stable_bytes = safe_split;
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    hash_str_sample(&partial[..safe_split], &mut h);
                    state.stable_sample_hash = std::hash::Hasher::finish(&h);
                }

                // Check if the remaining suffix opens an unclosed fenced code block
                // with no box-drawing diagrams; if so, switch into O(delta) OpenFence mode.
                let rem = &partial[state.stable_bytes..];
                if !partial.contains("<think>") && !partial.contains("</think>") {
                    let mut skip = 0usize;
                    for raw in rem.split_inclusive('\n') {
                        if raw.trim().is_empty() && raw.ends_with('\n') {
                            skip += raw.len();
                        } else {
                            break;
                        }
                    }
                    let after_blank = &rem[skip..];
                    if let Some(nl_idx) = after_blank.find('\n') {
                        let first = after_blank[..nl_idx].trim_end_matches('\r');
                        let trimmed = first.trim_start();
                        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                            let fence_byte = trimmed.as_bytes()[0];
                            let fence_len =
                                trimmed.bytes().take_while(|&b| b == fence_byte).count();
                            let body_after_open = &after_blank[nl_idx + 1..];
                            let has_closing_or_box = body_after_open.lines().any(|l| {
                                let t = l.trim_start();
                                t.bytes().take_while(|&b| b == fence_byte).count() >= fence_len
                                    || is_box_diagram_line(l)
                            });
                            let lang = trimmed[fence_len..].trim();
                            // Keep Mermaid in the live suffix so closing the fence
                            // can replace all source rows with the finished diagram.
                            if fence_len >= 3
                                && !has_closing_or_box
                                && !crate::markdown::is_mermaid_fence(lang)
                            {
                                let surface = Style::default().bg(theme::BLOCK_BG);
                                let mut top = vec![Span::styled("  ", surface)];
                                if !lang.is_empty() {
                                    top.push(Span::styled(
                                        lang.to_owned(),
                                        surface.fg(theme::MUTED),
                                    ));
                                }
                                let mut body = Vec::with_capacity(2);
                                if state.stable_lines.is_empty() {
                                    body.push(role_header(
                                        AiRole::Assistant,
                                        Some("agent_progress"),
                                        false,
                                        None,
                                    ));
                                } else {
                                    body.push(Line::default());
                                }
                                body.push(markdown_code_surface_line(top, body_w as usize));
                                let mut chunk = Vec::new();
                                push_railed(&mut chunk, body, RailKind::Guide, width);
                                let mut open_plain = String::new();
                                if !lang.is_empty() {
                                    open_plain.push_str(lang);
                                }
                                let base_offset =
                                    if !state.stable_plain.is_empty() && !open_plain.is_empty() {
                                        state.stable_plain.push_str("\n\n");
                                        state.stable_plain_chars += 2;
                                        state.stable_plain_chars
                                    } else {
                                        state.stable_plain_chars
                                    };
                                let stable_vec = std::rc::Rc::make_mut(&mut state.stable_lines);
                                append_selectable_lines_with_offset(
                                    stable_vec,
                                    chunk,
                                    usize::MAX,
                                    &open_plain,
                                    base_offset,
                                );
                                state.stable_plain_chars += open_plain.chars().count();
                                state.stable_plain.push_str(&open_plain);
                                let new_offset = state.stable_bytes + skip + nl_idx + 1;
                                state.stable_bytes = new_offset;
                                let mut h = std::collections::hash_map::DefaultHasher::new();
                                hash_str_sample(&partial[..new_offset], &mut h);
                                state.stable_sample_hash = std::hash::Hasher::finish(&h);
                                state.mode = PartialStreamMode::OpenFence(fence_byte, fence_len);
                                // Immediately finalize any complete lines already present in the open fence.
                                let slice = &partial[state.stable_bytes..];
                                let code_style = surface.fg(theme::FG);
                                let mut offset = state.stable_bytes;
                                let mut new_code_lines: Vec<Line<'static>> = Vec::new();
                                let mut new_plain = String::new();
                                for raw_line in slice.split_inclusive('\n') {
                                    if !raw_line.ends_with('\n') {
                                        break;
                                    }
                                    let line = raw_line
                                        .strip_suffix('\n')
                                        .unwrap_or(raw_line)
                                        .strip_suffix('\r')
                                        .unwrap_or(raw_line);
                                    new_code_lines.push(markdown_code_surface_line(
                                        vec![
                                            Span::styled("  ", surface),
                                            Span::styled(line.to_owned(), code_style),
                                        ],
                                        body_w as usize,
                                    ));
                                    if !new_plain.is_empty() {
                                        new_plain.push('\n');
                                    }
                                    new_plain.push_str(line);
                                    offset += raw_line.len();
                                }
                                if offset > state.stable_bytes {
                                    let mut chunk = Vec::new();
                                    push_railed(&mut chunk, new_code_lines, RailKind::Guide, width);
                                    let base_offset = if !state.stable_plain.is_empty()
                                        && !new_plain.is_empty()
                                    {
                                        state.stable_plain.push('\n');
                                        state.stable_plain_chars += 1;
                                        state.stable_plain_chars
                                    } else {
                                        state.stable_plain_chars
                                    };
                                    let stable_vec = std::rc::Rc::make_mut(&mut state.stable_lines);
                                    append_selectable_lines_with_offset(
                                        stable_vec,
                                        chunk,
                                        usize::MAX,
                                        &new_plain,
                                        base_offset,
                                    );
                                    state.stable_plain_chars += new_plain.chars().count();
                                    state.stable_plain.push_str(&new_plain);
                                    state.stable_bytes = offset;
                                    let mut h = std::collections::hash_map::DefaultHasher::new();
                                    hash_str_sample(&partial[..offset], &mut h);
                                    state.stable_sample_hash = std::hash::Hasher::finish(&h);
                                }
                            }
                        }
                    }
                }
            }

            // 3. Long plain single paragraph without `\n\n`: finalize completed
            // wrapped prefix rows so continuous token streams stay O(delta).
            if matches!(
                state.mode,
                PartialStreamMode::TopLevel | PartialStreamMode::PlainParagraph
            ) {
                let at_start = state.mode == PartialStreamMode::TopLevel;
                let rem = &partial[state.stable_bytes..];
                if is_plain_streaming_paragraph(rem, at_start)
                    && let Some((consumed, wrapped_rows)) =
                        split_plain_wrapped_prefix(rem, body_w as usize)
                {
                    let mut body = Vec::with_capacity(wrapped_rows.len() + 1);
                    let had_stable_lines = !state.stable_lines.is_empty();
                    if !had_stable_lines {
                        body.push(role_header(
                            AiRole::Assistant,
                            Some("agent_progress"),
                            false,
                            None,
                        ));
                    } else if at_start {
                        body.push(Line::default());
                    }
                    for row_text in wrapped_rows {
                        body.push(Line::raw(row_text));
                    }
                    let mut chunk = Vec::new();
                    push_railed(&mut chunk, body, RailKind::Guide, width);
                    let new_plain = &rem[..consumed];
                    let base_offset = if at_start && !state.stable_plain.is_empty() {
                        state.stable_plain.push_str("\n\n");
                        state.stable_plain_chars += 2;
                        state.stable_plain_chars
                    } else {
                        state.stable_plain_chars
                    };
                    let stable_vec = std::rc::Rc::make_mut(&mut state.stable_lines);
                    append_selectable_lines_with_offset(
                        stable_vec,
                        chunk,
                        usize::MAX,
                        new_plain,
                        base_offset,
                    );
                    state.stable_plain_chars += new_plain.chars().count();
                    state.stable_plain.push_str(new_plain);
                    state.stable_bytes += consumed;
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    hash_str_sample(&partial[..state.stable_bytes], &mut h);
                    state.stable_sample_hash = std::hash::Hasher::finish(&h);
                    state.mode = PartialStreamMode::PlainParagraph;
                }
            }

            // Render ONLY the live streaming suffix after `state.stable_bytes`.
            let suffix = &partial[state.stable_bytes..];
            let (body, suffix_plain, plain_sep) = match state.mode {
                PartialStreamMode::OpenFence(_, _) => {
                    let surface = Style::default().bg(theme::BLOCK_BG);
                    let code_style = surface.fg(theme::FG);
                    let mut body = Vec::with_capacity(2);
                    if !suffix.is_empty() {
                        body.push(markdown_code_surface_line(
                            vec![
                                Span::styled("  ", surface),
                                Span::styled(suffix.to_owned(), code_style),
                            ],
                            body_w as usize,
                        ));
                    }
                    body.push(markdown_code_surface_line(
                        vec![Span::styled("  ", surface)],
                        body_w as usize,
                    ));
                    (body, suffix.to_owned(), "\n")
                }
                PartialStreamMode::PlainParagraph => {
                    let body = if suffix.is_empty() {
                        Vec::new()
                    } else {
                        vec![Line::raw(suffix.to_owned())]
                    };
                    (body, suffix.to_owned(), "")
                }
                PartialStreamMode::TopLevel => {
                    let md_suffix = render_markdown_width(suffix, body_w);
                    let suffix_plain = rendered_markdown_plain_text(&md_suffix);
                    let mut body = Vec::with_capacity(md_suffix.len() + 1);
                    let had_stable_lines = !state.stable_lines.is_empty();
                    if !had_stable_lines {
                        body.push(role_header(
                            AiRole::Assistant,
                            Some("agent_progress"),
                            false,
                            None,
                        ));
                    } else if !md_suffix.is_empty() {
                        body.push(Line::default());
                    }
                    body.extend(md_suffix);
                    (body, suffix_plain, "\n\n")
                }
            };
            let mut body = body;
            if is_waiting {
                let cursor = Span::styled(
                    STREAM_CURSOR,
                    fg(theme::ACCENT).add_modifier(Modifier::SLOW_BLINK),
                );
                match body.last_mut() {
                    Some(last) => last.spans.push(cursor),
                    None => body.push(Line::from(cursor)),
                }
            }
            let mut chunk = Vec::new();
            push_railed(&mut chunk, body, RailKind::Guide, width);
            let mut suffix_lines = Vec::with_capacity(chunk.len() + 1);
            let has_stable_plain = !state.stable_plain.is_empty();
            let suffix_offset = if has_stable_plain && !suffix_plain.is_empty() {
                state.stable_plain_chars + plain_sep.len()
            } else {
                state.stable_plain_chars
            };
            append_selectable_lines_with_offset(
                &mut suffix_lines,
                chunk,
                usize::MAX,
                &suffix_plain,
                suffix_offset,
            );
            append_blank(&mut suffix_lines);

            let full_plain = if !has_stable_plain {
                suffix_plain
            } else if suffix_plain.is_empty() {
                state.stable_plain.clone()
            } else {
                let mut combined = String::with_capacity(
                    state.stable_plain.len() + plain_sep.len() + suffix_plain.len(),
                );
                combined.push_str(&state.stable_plain);
                combined.push_str(plain_sep);
                combined.push_str(&suffix_plain);
                combined
            };
            let block = ChatBlock {
                key: usize::MAX,
                text: std::rc::Rc::new(full_plain),
            };
            if !state.stable_lines.is_empty() {
                partial_stable_lines = Some(std::rc::Rc::clone(&state.stable_lines));
            }
            tail_post.extend(suffix_lines.iter().cloned());
            tail_blocks.push(block.clone());

            state.full_len = partial.len();
            state.full_hash = full_hash;
            state.waiting = is_waiting;
            state.suffix_lines = suffix_lines;
            state.block = block;
            cache.partial = Some(state);
        }
    } else {
        cache.partial = None;
    }

    let shows_thought = !agent.effective_partial_reasoning().is_empty()
        || messages
            .last()
            .is_some_and(|m| m.source.as_deref() == Some("acp_reasoning"));
    let shows_tool = messages
        .iter()
        .rev()
        .take_while(|m| m.role != AiRole::User)
        .any(|m| {
            m.source.as_deref() == Some("acp_activity")
                && matches!(
                    m.reasoning_content.as_deref(),
                    Some("in_progress" | "pending")
                )
        });
    let custom_tool_status = agent
        .tool_status
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty() && *text != "Teshi is thinking...");
    if !active_turn_folded
        && agent.status == AiStatus::Waiting
        && agent.partial_response().is_empty()
        && !shows_thought
        && !shows_tool
        && (custom_tool_status.is_some()
            || agent
                .chat
                .last_activity
                .is_some_and(|time| time.elapsed() >= std::time::Duration::from_millis(350)))
    {
        let label = custom_tool_status
            .map(str::to_owned)
            .unwrap_or_else(|| crate::i18n::t("chat.waiting").to_string());
        append_unselectable(
            &mut tail_post,
            vec![Line::from(vec![
                Span::styled(QUIET_RAIL, fg(theme::BORDER)),
                Span::styled(format!("{} ", thinking_pulse_frame()), fg(theme::PRIMARY)),
                Span::styled(label, muted()),
            ])],
        );
        append_blank(&mut tail_post);
    }
    let mut permission = Vec::new();
    push_acp_permission_prompt(&mut permission, app, width);
    append_unselectable(&mut tail_post, permission);
    if agent.turn_cancelled() {
        let label = crate::i18n::t("chat.continue_button");
        let (_, chip_style) = theme::action_chip_styles(theme::ActionTone::Primary);
        tail_post.push(std::rc::Rc::new(ChatProjectedLine {
            line: Line::from(vec![
                Span::styled(QUIET_RAIL, fg(theme::BORDER)),
                Span::styled(label, chip_style),
            ]),
            source: None,
            action: Some(crate::keymap::Action::AiContinueTask),
            guide_action: None,
            image: None,
        }));
        append_blank(&mut tail_post);
    }
    carry_rail_through_gaps(&mut tail_pre);
    carry_rail_through_gaps(&mut tail_post);

    // Bridge trailing blank lines between `tail_pre` (e.g. expanded active turn
    // header or partial reasoning) and the first row of `partial_stable` /
    // `tail_post` so the left guide rail stays continuous across live segments.
    let first_after_pre = partial_stable_lines
        .iter()
        .flat_map(|v| v.iter())
        .chain(tail_post.iter())
        .find(|row| !row.line.spans.is_empty());
    if first_after_pre.is_some_and(|row| starts_with_agent_rail(row)) {
        let trailing_blanks = tail_pre
            .iter()
            .rev()
            .take_while(|row| row.line.spans.is_empty())
            .count();
        if trailing_blanks > 0
            && trailing_blanks < tail_pre.len()
            && starts_with_agent_rail(&tail_pre[tail_pre.len() - trailing_blanks - 1])
        {
            let start_blank = tail_pre.len() - trailing_blanks;
            for row in &mut tail_pre[start_blank..] {
                *row = std::rc::Rc::new(ChatProjectedLine {
                    line: Line::from(Span::styled(QUIET_RAIL, fg(theme::BORDER))),
                    source: None,
                    action: None,
                    guide_action: None,
                    image: None,
                });
            }
        }
    }

    // Bridge trailing blank lines between `history_lines` and the first live
    // tail row without cloning/mutating `history_lines`.
    let first_tail_row = tail_pre
        .iter()
        .chain(partial_stable_lines.iter().flat_map(|v| v.iter()))
        .chain(tail_post.iter())
        .find(|row| !row.line.spans.is_empty());
    let bridged_history_blanks = if first_tail_row.is_some_and(|row| starts_with_agent_rail(row)) {
        let trailing_blanks = history_lines
            .iter()
            .rev()
            .take_while(|row| row.line.spans.is_empty())
            .count();
        if trailing_blanks > 0
            && trailing_blanks < history_lines.len()
            && starts_with_agent_rail(&history_lines[history_lines.len() - trailing_blanks - 1])
        {
            trailing_blanks
        } else {
            0
        }
    } else {
        0
    };
    let bridge_line = std::rc::Rc::new(ChatProjectedLine {
        line: Line::from(Span::styled(QUIET_RAIL, fg(theme::BORDER))),
        source: None,
        action: None,
        guide_action: None,
        image: None,
    });
    let projection = std::rc::Rc::new(ChatProjection {
        lines: ProjectedLineVec {
            history: history_lines,
            bridged_history_blanks,
            bridge_line,
            tail_pre,
            partial_stable: partial_stable_lines,
            tail_post,
        },
        blocks: ChatBlockList {
            history: history_blocks,
            tail: tail_blocks,
        },
        user_anchors,
    });
    cache.full = full_key.map(|key| (key, std::rc::Rc::clone(&projection)));
    projection
}

fn active_chat_placement(app: &App) -> Option<ChatPlacement> {
    match app.active_tab {
        crate::app::MainTab::Ai => Some(ChatPlacement::Tab),
        crate::app::MainTab::MindMap if app.mindmap_ai_panel_visible => {
            Some(ChatPlacement::Embedded)
        }
        _ => None,
    }
}

/// Map a terminal cell in the active chat history to a stable source anchor.
pub(crate) fn chat_anchor_at(app: &App, col: u16, row: u16) -> Option<ChatAnchor> {
    let placement = active_chat_placement(app)?;
    let rect = app.chat_history_rect?;
    if !rect.contains(ratatui::layout::Position::new(col, row)) {
        return None;
    }
    let projection =
        build_chat_projection(app, rect.width as usize, rect.height as usize, placement);
    let total = projection.lines.len();
    let height = rect.height as usize;
    let max_start = total.saturating_sub(height);
    let start = app.agent().chat_scroll_start(max_start);
    projection.anchor_at(
        start + row.saturating_sub(rect.y) as usize,
        col.saturating_sub(rect.x) as usize,
    )
}

/// Reconstruct the selected rendered chat text for the active agent.
pub(crate) fn selected_chat_text(app: &App) -> Option<String> {
    let selection = app.chat_selection?;
    if selection.agent_id != app.selected_agent {
        return None;
    }
    let placement = active_chat_placement(app)?;
    let rect = app.chat_history_rect?;
    let projection =
        build_chat_projection(app, rect.width as usize, rect.height as usize, placement);
    projection.selected_text(selection)
}

fn rail_body_width(width: usize) -> u16 {
    width.saturating_sub(RAIL.width()).min(u16::MAX as usize) as u16
}

fn inner_rail_body_width(width: usize) -> u16 {
    width
        .saturating_sub(QUIET_RAIL.width() + INNER_GUIDE.width())
        .min(u16::MAX as usize) as u16
}

/// Formats a message's Unix millisecond timestamp in local time: `HH:MM` for
/// today, or `MM-DD HH:MM` for earlier/other dates.
fn format_message_timestamp(timestamp_ms: Option<i64>, today: chrono::NaiveDate) -> Option<String> {
    let ms = timestamp_ms?;
    let utc = chrono::DateTime::from_timestamp_millis(ms)?;
    let local = utc.with_timezone(&chrono::Local);
    if local.date_naive() == today {
        Some(local.format("%H:%M").to_string())
    } else {
        Some(local.format("%m-%d %H:%M").to_string())
    }
}

fn role_header(
    role: AiRole,
    source: Option<&str>,
    completed: bool,
    timestamp: Option<&str>,
) -> Line<'static> {
    let (label, color) = match role {
        AiRole::User => (crate::i18n::t("chat.role.you"), theme::ACCENT),
        _ if source == Some("agent_progress") => (crate::i18n::t("chat.role.teshi"), theme::MUTED),
        _ => (crate::i18n::t("chat.role.teshi"), theme::SUCCESS),
    };
    let mut spans = Vec::with_capacity(4);
    if let Some(source) = source.filter(|source| *source != "agent_progress") {
        spans.push(Span::styled(format!("[{source}] "), muted()));
    }
    spans.push(Span::styled(label, fg(color).add_modifier(Modifier::BOLD)));
    if completed {
        spans.push(Span::styled(
            " ✓",
            fg(theme::SUCCESS).add_modifier(Modifier::BOLD),
        ));
    }
    if let Some(ts) = timestamp {
        spans.push(Span::styled(format!(" {ts}"), muted()));
    }
    Line::from(spans)
}

/// Which left rail a block carries.
///
/// The rail marks the column, not the block state: every row of a block shares one rail
/// so a turn reads as one column. Only two boundaries change it — the accent bar opens a
/// user turn, and the green bar marks every answer that finished.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RailKind {
    /// Accent bar that opens a user turn.
    User,
    /// Green bar on a finished answer.
    Answer,
    /// Quarter-block guide for thinking, tools and unfinished replies.
    Guide,
}

impl RailKind {
    fn glyph(self) -> &'static str {
        match self {
            RailKind::Guide => QUIET_RAIL,
            RailKind::User | RailKind::Answer => RAIL,
        }
    }

    fn color(self) -> ratatui::style::Color {
        match self {
            RailKind::User => theme::ACCENT,
            RailKind::Answer => theme::SUCCESS,
            RailKind::Guide => theme::BORDER,
        }
    }
}

/// Wraps `lines` to the space right of the rail and prefixes every row with `rail`,
/// so wrapped continuation rows stay visually grouped.
/// Returns the output row where each input line starts, so callers can attach
/// row-level hitboxes after wrapping.
fn push_railed(
    out: &mut Vec<Line<'static>>,
    lines: Vec<Line<'static>>,
    rail: RailKind,
    width: usize,
) -> Vec<usize> {
    let body_width = rail_body_width(width) as usize;
    let rail = Span::styled(rail.glyph(), fg(rail.color()));
    let mut starts = Vec::with_capacity(lines.len());
    for line in lines {
        starts.push(out.len());
        for row in wrap_line_to_width(line, body_width) {
            let mut spans = Vec::with_capacity(row.spans.len() + 1);
            spans.push(rail.clone());
            spans.extend(row.spans);
            out.push(Line::from(spans));
        }
    }
    starts
}

/// Wraps `lines` inside both the outer turn rail (`▎ `) and an expanded block's
/// inner vertical guide (`│ `), aligning body text directly under the header label.
fn push_inner_railed(out: &mut Vec<Line<'static>>, lines: Vec<Line<'static>>, width: usize) {
    let body_width = inner_rail_body_width(width) as usize;
    let outer = Span::styled(QUIET_RAIL, fg(theme::BORDER));
    let inner = Span::styled(INNER_GUIDE, fg(theme::BORDER));
    for line in lines {
        for row in wrap_line_to_width(line, body_width) {
            let mut spans = Vec::with_capacity(row.spans.len() + 2);
            spans.push(outer.clone());
            spans.push(inner.clone());
            spans.extend(row.spans);
            out.push(Line::from(spans));
        }
    }
}

/// Tone down regular markdown foreground to `MUTED` for expanded thinking while
/// keeping syntax accents (inline code, headings, emphasis) intact.
fn quiet_markdown_style(style: Style) -> Style {
    let mut out = muted().patch(style);
    if out.fg == Some(theme::FG) {
        out.fg = Some(theme::MUTED);
    }
    out
}

/// Live estimated token count and throughput for a streaming reasoning or reply block.
#[derive(Clone, Copy, Default)]
struct StreamProgress {
    tokens: usize,
    speed: Option<usize>,
}

fn live_stream_metrics(
    rate: &crate::chat_state::OutputRate,
    text: &str,
    now: std::time::Instant,
) -> StreamProgress {
    let recorded = rate.tokens();
    StreamProgress {
        tokens: if recorded > 0 {
            recorded
        } else {
            crate::chat_state::estimate_tokens(text)
        },
        speed: rate.speed(now),
    }
}

fn stream_progress_suffix(progress: StreamProgress) -> String {
    if progress.tokens == 0 {
        return String::new();
    }
    let tokens = crate::chat_state::format_token_count(progress.tokens);
    match progress.speed {
        Some(speed) => {
            let key = if progress.tokens == 1 {
                "chat.stream.speed.one"
            } else {
                "chat.stream.speed.other"
            };
            let speed_text = speed.to_string();
            crate::i18n::fill(
                crate::i18n::t(key),
                &[("tokens", tokens.as_str()), ("speed", speed_text.as_str())],
            )
        }
        None => {
            let key = if progress.tokens == 1 {
                "chat.stream.tokens.one"
            } else {
                "chat.stream.tokens.other"
            };
            crate::i18n::fill(crate::i18n::t(key), &[("tokens", tokens.as_str())])
        }
    }
}

/// Build a single-row status body (`▸ <label><suffix>`) fitted to `available` cells.
fn fitted_live_status_spans(
    label: &str,
    label_style: Style,
    suffix: &str,
    available: usize,
) -> Vec<Span<'static>> {
    let prefix = "▸ ";
    let full_width = prefix.width() + label.width() + suffix.width();
    if full_width <= available {
        let mut spans = vec![
            Span::styled(prefix, muted()),
            Span::styled(label.to_owned(), label_style),
        ];
        if !suffix.is_empty() {
            spans.push(Span::styled(suffix.to_owned(), muted()));
        }
        return spans;
    }
    let after_prefix = available.saturating_sub(prefix.width());
    if label.width() <= after_prefix {
        let suffix_room = after_prefix.saturating_sub(label.width());
        let mut spans = vec![
            Span::styled(prefix, muted()),
            Span::styled(label.to_owned(), label_style),
        ];
        if suffix_room > 0 && !suffix.is_empty() {
            spans.push(Span::styled(activity_summary(suffix, suffix_room), muted()));
        }
        return spans;
    }
    vec![Span::styled(
        activity_summary(&format!("{prefix}{label}{suffix}"), available),
        label_style,
    )]
}

/// Render the single-line live status shown while the active turn's process is folded.
fn build_live_process_line(
    agent: &crate::app::AgentThread,
    turn_messages: &[AiChatMessage],
    tool_results: &std::collections::HashMap<&str, bool>,
    width: usize,
    now: std::time::Instant,
    workspace_root: Option<&std::path::Path>,
) -> Line<'static> {
    let available = rail_body_width(width) as usize;
    let partial_reasoning = agent.effective_partial_reasoning();
    let partial_response = agent.partial_response();

    let running_acp_tool = turn_messages.iter().rev().find(|m| {
        m.source.as_deref() == Some("acp_activity")
            && matches!(
                m.reasoning_content.as_deref(),
                Some("in_progress" | "pending")
            )
    });
    let running_native_tool = turn_messages.iter().rev().find_map(|m| {
        m.tool_calls
            .as_ref()?
            .iter()
            .rev()
            .find(|tc| !tool_result_present(tool_results, &tc.id))
    });
    let has_running_tool = running_acp_tool.is_some() || running_native_tool.is_some();

    let live_acp_reasoning = agent.status == AiStatus::Waiting
        && partial_response.is_empty()
        && !has_running_tool
        && turn_messages
            .last()
            .is_some_and(|m| m.source.as_deref() == Some("acp_reasoning"));
    let live_native_reasoning = agent.status == AiStatus::Waiting
        && partial_response.is_empty()
        && !has_running_tool
        && !partial_reasoning.is_empty();

    let mut spans = vec![Span::styled(QUIET_RAIL, fg(theme::BORDER))];

    if live_native_reasoning || live_acp_reasoning {
        let text = if live_native_reasoning {
            partial_reasoning
        } else {
            turn_messages
                .last()
                .and_then(|m| m.reasoning_content.as_deref())
                .unwrap_or_default()
        };
        let progress = live_stream_metrics(&agent.chat.reasoning_rate, text, now);
        let suffix = stream_progress_suffix(progress);
        spans.extend(fitted_live_status_spans(
            crate::i18n::t("chat.thinking"),
            fg(theme::PRIMARY),
            &suffix,
            available,
        ));
        return Line::from(spans);
    }

    if let Some(msg) = running_acp_tool {
        let (summary, subject) = crate::chat_state::external_summary_in(msg, workspace_root);
        let prefix = format!("▸ {} ", tool_spinner_frame());
        let room = available.saturating_sub(prefix.width());
        let fitted = fit_summary_with_subject(&summary, subject.as_deref(), room);
        spans.push(Span::styled("▸ ", muted()));
        spans.push(Span::styled(
            format!("{} ", tool_spinner_frame()),
            fg(theme::WARNING),
        ));
        spans.push(Span::styled(fitted, fg(theme::WARNING)));
        return Line::from(spans);
    }

    if let Some(call) = running_native_tool {
        let summary = crate::chat_state::native_summary_in(call, workspace_root);
        let prefix = format!("▸ {} ", tool_spinner_frame());
        let room = available.saturating_sub(prefix.width());
        spans.push(Span::styled("▸ ", muted()));
        spans.push(Span::styled(
            format!("{} ", tool_spinner_frame()),
            fg(theme::WARNING),
        ));
        spans.push(Span::styled(
            activity_summary(&summary, room),
            fg(theme::WARNING),
        ));
        return Line::from(spans);
    }

    if !partial_response.is_empty() {
        let progress = live_stream_metrics(&agent.chat.reply_rate, partial_response, now);
        let suffix = stream_progress_suffix(progress);
        spans.extend(fitted_live_status_spans(
            crate::i18n::t("chat.replying"),
            fg(theme::SUCCESS),
            &suffix,
            available,
        ));
        return Line::from(spans);
    }

    let custom_tool_status = agent
        .tool_status
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty() && *text != "Teshi is thinking...");
    if let Some(status) = custom_tool_status {
        if agent.status == AiStatus::Waiting {
            let prefix = format!("▸ {} ", thinking_pulse_frame());
            let room = available.saturating_sub(prefix.width());
            spans.push(Span::styled(prefix, fg(theme::PRIMARY)));
            spans.push(Span::styled(activity_summary(status, room), muted()));
        } else {
            let prefix = "▸ ";
            let room = available.saturating_sub(prefix.width());
            spans.push(Span::styled(prefix, muted()));
            spans.push(Span::styled(activity_summary(status, room), muted()));
        }
        return Line::from(spans);
    }

    let summary = crate::chat_state::process_summary(turn_messages);
    let summary = if summary == "Activity" {
        crate::i18n::t("chat.activity").to_owned()
    } else {
        summary
    };
    let pulsing = agent.status == AiStatus::Waiting
        && agent
            .chat
            .last_activity
            .is_some_and(|time| time.elapsed() >= std::time::Duration::from_millis(350));
    if pulsing {
        let prefix = format!("▸ {} ", thinking_pulse_frame());
        let room = available.saturating_sub(prefix.width());
        spans.push(Span::styled("▸ ", muted()));
        spans.push(Span::styled(
            format!("{} ", thinking_pulse_frame()),
            fg(theme::PRIMARY),
        ));
        spans.extend(fit_activity_header_spans("", &summary, None, room, muted()));
    } else {
        spans.extend(fit_activity_header_spans(
            "▸ ",
            &summary,
            None,
            available,
            muted(),
        ));
    }
    Line::from(spans)
}

fn tool_result_present(
    tool_results: &std::collections::HashMap<&str, bool>,
    tool_call_id: &str,
) -> bool {
    tool_results.contains_key(tool_call_id)
}

/// How one message is drawn: its thinking open or folded, its reasoning shown, its
/// stream still running, and whether it finished a turn.
#[derive(Clone, Copy)]
struct MessageDisplay {
    expanded: bool,
    show_reasoning: bool,
    live: Option<StreamProgress>,
    completed: bool,
}

fn push_plan_card(out: &mut Vec<Line<'static>>, content: &str, width: usize) {
    let available = rail_body_width(width) as usize;
    let mut body = vec![Line::from(Span::styled(
        activity_summary("Plan", available),
        fg(theme::PRIMARY).add_modifier(Modifier::BOLD),
    ))];
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let styled = if let Some(rest) = trimmed.strip_prefix("[x] ") {
            Line::from(vec![
                Span::styled("✓ ", fg(theme::SUCCESS).add_modifier(Modifier::BOLD)),
                Span::styled(rest.to_owned(), muted()),
            ])
        } else if let Some(rest) = trimmed.strip_prefix("[~] ") {
            Line::from(vec![
                Span::styled("◐ ", fg(theme::ACCENT).add_modifier(Modifier::BOLD)),
                Span::styled(rest.to_owned(), fg(theme::FG)),
            ])
        } else if let Some(rest) = trimmed.strip_prefix("[ ] ") {
            Line::from(vec![
                Span::styled("○ ", muted()),
                Span::styled(rest.to_owned(), fg(theme::FG)),
            ])
        } else {
            Line::styled(trimmed.to_owned(), fg(theme::FG))
        };
        body.push(styled);
    }
    push_railed(out, body, RailKind::Guide, width);
}

fn push_message(
    out: &mut Vec<Line<'static>>,
    app: &App,
    msg: &AiChatMessage,
    width: usize,
    today: chrono::NaiveDate,
    display: MessageDisplay,
    tool_results: &std::collections::HashMap<&str, bool>,
) -> (Option<usize>, Vec<(usize, usize)>) {
    let entry = out.len();
    if msg.source.as_deref() == Some("acp_reasoning") {
        push_thinking_state(
            out,
            msg.reasoning_content.as_deref().unwrap_or_default(),
            width,
            display.expanded,
            display.live,
        );
        return (None, Vec::new());
    }
    if msg.source.as_deref() == Some("acp_plan") {
        push_plan_card(out, &msg.content, width);
        return (None, Vec::new());
    }
    if let Some(reasoning) = &msg.reasoning_content
        && !reasoning.is_empty()
        && display.show_reasoning
    {
        push_thinking_state(out, reasoning, width, display.expanded, display.live);
        if display.expanded {
            out.push(Line::from(Span::styled(QUIET_RAIL, fg(theme::BORDER))));
        }
    }
    let progress = msg.source.as_deref() == Some("agent_progress")
        || msg
            .tool_calls
            .as_ref()
            .is_some_and(|calls| !calls.is_empty());
    let timestamp = format_message_timestamp(msg.timestamp_ms, today);
    let mut body = vec![role_header(
        msg.role,
        if progress {
            Some("agent_progress")
        } else {
            msg.source.as_deref()
        },
        display.completed,
        timestamp.as_deref(),
    )];
    let content = shown_content(msg, &app.project.root_dir);
    let mut code_blocks = Vec::new();
    if !content.is_empty() {
        let (lines, blocks) = crate::markdown::render_markdown_width_with_code_blocks(
            &content,
            rail_body_width(width),
        );
        let lines = if shows_transcript_images(msg) {
            style_image_placeholders(lines, msg.role)
        } else {
            lines
        };
        body.extend(lines);
        code_blocks = blocks;
    }
    if let Some(tool_calls) = &msg.tool_calls {
        body.extend(
            tool_calls
                .iter()
                .map(|tc| tool_call_line(app, tc, tool_results)),
        );
    }
    let rail = match msg.role {
        AiRole::User => RailKind::User,
        _ if display.completed && !progress => RailKind::Answer,
        _ => RailKind::Guide,
    };
    if msg.role == AiRole::User {
        for line in &mut body {
            line.style = line.style.bg(theme::CHAT_USER_BG);
        }
    }
    let starts = push_railed(out, body, rail, width);
    let header_copy_row = (!msg.content.trim().is_empty())
        .then(|| starts.first().map(|&row| row.saturating_sub(entry)))
        .flatten();
    // The role header occupies body row 0; the markdown rows follow it.
    let code_block_rows = code_blocks
        .into_iter()
        .enumerate()
        .filter(|(_, block)| block.copy_label && block.line + 1 < starts.len())
        .map(|(block_index, block)| {
            let row = starts[block.line + 1].saturating_sub(entry);
            (row, block_index)
        })
        .collect();
    (header_copy_row, code_block_rows)
}

/// Fits compact activity labels in terminal cells, including wide Unicode.
fn activity_summary(text: &str, width: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.width() <= width {
        return text;
    }
    if width == 0 {
        return String::new();
    }
    let mut result = String::new();
    let mut cells = 0;
    for ch in text.chars() {
        let size = ch.width().unwrap_or(0);
        if cells + size > width.saturating_sub(1) {
            break;
        }
        result.push(ch);
        cells += size;
    }
    result.push('…');
    result
}

/// Fits the queued-message line, clipping the message preview before the hints.
///
/// The trailing state tells the user how to resume a paused queue, so it must
/// survive narrow chat panels; the preview is the least useful part.
fn queue_summary(count: usize, preview: &str, state: &str, width: usize) -> String {
    let prefix = crate::i18n::t("chat.queued").replace("{count}", &count.to_string());
    let tail = crate::i18n::fill(crate::i18n::t("chat.queued.tail"), &[("state", state)]);
    let preview = preview.split_whitespace().collect::<Vec<_>>().join(" ");
    let budget = width.saturating_sub(prefix.width() + tail.width());
    // Without room for one preview cell plus its ellipsis, clip the whole line.
    if budget < 2 {
        return activity_summary(&format!("{prefix}{preview}{tail}"), width);
    }
    format!("{prefix}{}{tail}", activity_summary(&preview, budget))
}

/// Computes how many rows the queued-message dock takes without starving chat history.
///
/// One queued item keeps a compact single row; multiple items expand up to four rows
/// on taller terminals so each pending follow-up is visible and individually actionable.
fn queue_dock_height(queue_len: usize, inner_height: u16) -> u16 {
    if queue_len == 0 || inner_height < 8 {
        return 0;
    }
    let max_rows = if inner_height >= 16 {
        4
    } else if inner_height >= 12 {
        2
    } else {
        1
    };
    queue_len.min(max_rows) as u16
}

/// Fit a queue row's message preview before its optional suffix so narrow
/// terminals always keep the message text readable instead of hiding it behind hints.
fn fit_queue_preview_and_suffix(preview: &str, suffix: &str, available: usize) -> (String, String) {
    if available < 2 {
        return (String::new(), String::new());
    }
    if suffix.is_empty() {
        return (activity_summary(preview, available), String::new());
    }
    if preview.width() + suffix.width() <= available {
        return (preview.to_string(), suffix.to_string());
    }
    let min_preview = preview.width().min(12);
    if available >= min_preview + 6 {
        let preview_budget = if preview.width() <= min_preview {
            preview.width()
        } else {
            available.saturating_sub(suffix.width()).max(min_preview)
        };
        let clipped_preview = activity_summary(preview, preview_budget);
        let tail_budget = available.saturating_sub(clipped_preview.width());
        let clipped_suffix = if tail_budget >= 6 {
            activity_summary(suffix, tail_budget)
        } else {
            String::new()
        };
        (clipped_preview, clipped_suffix)
    } else {
        (activity_summary(preview, available), String::new())
    }
}

/// Renders one or more queued follow-up rows with per-item clickable `Now` and `Edit` chips.
fn render_queue_dock(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let count = app.agent().chat.queue.len();
    if count == 0 {
        return;
    }
    let running = matches!(
        app.agent().status,
        AiStatus::Waiting | AiStatus::AwaitingApproval
    );
    let rows = usize::from(area.height);
    let full_now_label = crate::i18n::t("chat.queue.btn.send_now");
    let full_edit_label = crate::i18n::t("chat.queue.btn.edit");
    let compact_now_label = crate::i18n::t("chat.queue.btn.send_now.compact");
    let compact_edit_label = crate::i18n::t("chat.queue.btn.edit.compact");
    let full_now_w = full_now_label.width() as u16;
    let full_edit_w = full_edit_label.width() as u16;
    let full_both_w = full_now_w.saturating_add(1).saturating_add(full_edit_w);
    let compact_now_w = compact_now_label.width() as u16;
    let compact_edit_w = compact_edit_label.width() as u16;
    let compact_both_w = compact_now_w
        .saturating_add(1)
        .saturating_add(compact_edit_w);
    let (send_now_label, edit_label, send_now_w, edit_w, show_now, show_edit, buttons_w) =
        if area.width >= full_both_w.saturating_add(20) {
            (
                full_now_label,
                full_edit_label,
                full_now_w,
                full_edit_w,
                true,
                true,
                full_both_w,
            )
        } else if area.width >= compact_both_w.saturating_add(10) {
            (
                compact_now_label,
                compact_edit_label,
                compact_now_w,
                compact_edit_w,
                true,
                true,
                compact_both_w,
            )
        } else if area.width >= compact_now_w.saturating_add(8) {
            (
                compact_now_label,
                compact_edit_label,
                compact_now_w,
                compact_edit_w,
                true,
                false,
                compact_now_w,
            )
        } else {
            (
                full_now_label,
                full_edit_label,
                full_now_w,
                full_edit_w,
                false,
                false,
                0,
            )
        };
    let previews: Vec<String> = app
        .agent()
        .chat
        .queue
        .iter()
        .take(rows)
        .map(|message| {
            crate::chat_images::collapse_mentions(message, &app.project.root_dir)
                .0
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let has_overflow = count > rows && rows >= 2;
    let visible_items = if has_overflow {
        rows - 1
    } else {
        count.min(rows)
    };
    let header_prefix = crate::i18n::t("chat.queued").replace("{count}", &count.to_string());
    let resume_hint = crate::i18n::t("chat.queue.resume");
    let more_hint = crate::i18n::t("chat.queue.more");

    for (idx, preview) in previews.iter().take(visible_items).enumerate() {
        let row_y = area.y + idx as u16;
        let text_width = area
            .width
            .saturating_sub(buttons_w.saturating_add(u16::from(buttons_w > 0)));
        let text_rect = Rect::new(area.x, row_y, text_width, 1);

        if rows == 1 {
            // Single-row mode (one queued message, or compact terminal height):
            // keep the full legacy `Queued N:` summary text on the left and
            // clickable action chips on the right when width allows.
            let line_text = if buttons_w == 0 {
                let state = if running { more_hint } else { resume_hint };
                queue_summary(count, preview, state, usize::from(text_width))
            } else if !running {
                let tail = format!(" · {resume_hint}");
                let available = usize::from(text_width).saturating_sub(header_prefix.width());
                let (clipped_preview, clipped_tail) =
                    fit_queue_preview_and_suffix(preview, &tail, available);
                if available < 2 {
                    activity_summary(
                        &format!("{header_prefix}{preview}{tail}"),
                        usize::from(text_width),
                    )
                } else {
                    format!("{header_prefix}{clipped_preview}{clipped_tail}")
                }
            } else {
                let budget = usize::from(text_width).saturating_sub(header_prefix.width());
                if budget < 2 {
                    activity_summary(
                        &format!("{header_prefix}{preview}"),
                        usize::from(text_width),
                    )
                } else {
                    format!("{header_prefix}{}", activity_summary(preview, budget))
                }
            };
            frame.render_widget(
                Paragraph::new(Line::styled(line_text, fg(theme::WARNING))),
                text_rect,
            );
        } else {
            // Multi-row mode: show numbered entries so every queued follow-up is visible.
            let number_prefix = if idx == 0 {
                format!("{header_prefix}1. ")
            } else {
                format!("  {}. ", idx + 1)
            };
            let suffix = if idx == 0 && !running {
                format!(" · {resume_hint}")
            } else {
                String::new()
            };
            let available = usize::from(text_width).saturating_sub(number_prefix.width());
            let (clipped_preview, clipped_suffix) =
                fit_queue_preview_and_suffix(preview, &suffix, available);
            let mut spans = vec![Span::styled(
                number_prefix,
                if idx == 0 {
                    fg(theme::WARNING).add_modifier(Modifier::BOLD)
                } else {
                    fg(theme::WARNING)
                },
            )];
            if !clipped_preview.is_empty() {
                spans.push(Span::styled(
                    clipped_preview,
                    if idx == 0 {
                        fg(theme::WARNING)
                    } else {
                        fg(theme::FG)
                    },
                ));
            }
            if !clipped_suffix.is_empty() {
                spans.push(Span::styled(clipped_suffix, muted()));
            }
            frame.render_widget(Paragraph::new(Line::from(spans)), text_rect);
        }

        if show_now {
            let mut cursor_x = area.right();
            if show_edit {
                cursor_x = cursor_x.saturating_sub(edit_w);
                let edit_rect = Rect::new(cursor_x, row_y, edit_w, 1);
                let hovered = app.mouse_position.is_some_and(|(mx, my)| {
                    edit_rect.contains(ratatui::layout::Position::new(mx, my))
                });
                let edit_style = if hovered {
                    Style::default()
                        .fg(theme::PRIMARY)
                        .bg(theme::HOVER_BG)
                        .add_modifier(Modifier::BOLD)
                } else {
                    muted()
                };
                frame.render_widget(Paragraph::new(edit_label).style(edit_style), edit_rect);
                app.clickable_regions.push(ClickableRegion::ActionButton {
                    rect: edit_rect,
                    action: crate::keymap::Action::AiEditQueuedAt(idx),
                    modal: false,
                });
                cursor_x = cursor_x.saturating_sub(1);
            }
            cursor_x = cursor_x.saturating_sub(send_now_w);
            let now_rect = Rect::new(cursor_x, row_y, send_now_w, 1);
            let hovered = app
                .mouse_position
                .is_some_and(|(mx, my)| now_rect.contains(ratatui::layout::Position::new(mx, my)));
            let (_, mut now_style) = theme::action_chip_styles(theme::ActionTone::Success);
            if hovered {
                now_style = Style::default()
                    .fg(theme::CHIP_FG)
                    .bg(theme::SUCCESS)
                    .add_modifier(Modifier::BOLD);
            }
            frame.render_widget(Paragraph::new(send_now_label).style(now_style), now_rect);
            app.clickable_regions.push(ClickableRegion::ActionButton {
                rect: now_rect,
                action: crate::keymap::Action::AiSendQueuedAt(idx),
                modal: false,
            });
        }
    }

    if has_overflow {
        let hidden = count - visible_items;
        let overflow = format!(
            "  {}",
            crate::i18n::fill(
                crate::i18n::t("chat.queue.overflow"),
                &[("count", &hidden.to_string())],
            )
        );
        let row_y = area.y + visible_items as u16;
        frame.render_widget(
            Paragraph::new(Line::styled(
                activity_summary(&overflow, usize::from(area.width)),
                muted(),
            )),
            Rect::new(area.x, row_y, area.width, 1),
        );
    }
}

/// Fit a single summary string into `width` cells, middle-cutting `subject`
/// (a display path) first so the filename stays visible before tail truncation.
fn fit_summary_with_subject(summary: &str, subject: Option<&str>, width: usize) -> String {
    let normalized = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.width() <= width {
        return normalized;
    }
    if let Some(path) = subject
        && !path.is_empty()
        && let Some(pos) = normalized.rfind(path)
    {
        let over = normalized.width().saturating_sub(width);
        let target = path.width().saturating_sub(over);
        if let Some(cut) = crate::chat_state::middle_cut_path(path, target) {
            let mut replaced = String::with_capacity(normalized.len());
            replaced.push_str(&normalized[..pos]);
            replaced.push_str(&cut);
            replaced.push_str(&normalized[pos + path.len()..]);
            return activity_summary(&replaced, width);
        }
    }
    activity_summary(&normalized, width)
}

/// Keep failure and interruption outcomes visible before clipping less useful details.
#[cfg(test)]
fn fit_activity_header(prefix: &str, summary: &str, width: usize) -> String {
    let spans = fit_activity_header_spans(prefix, summary, None, width, muted());
    spans.iter().map(|s| s.content.as_ref()).collect()
}

fn outcome_style(part: &str) -> Option<Style> {
    if part.ends_with(" failed") || part == "Failed" {
        Some(fg(theme::ERROR))
    } else if part.ends_with(" interrupted") || part == "Interrupted" {
        Some(fg(theme::WARNING))
    } else if matches!(part, "Pending" | "Unconfirmed") {
        Some(muted())
    } else {
        None
    }
}

/// Styled fold-row header matching iCode's `fit_fold_row`: arrow and ` · ` separators
/// stay muted, body clauses take `body_style`, and failure/interruption outcomes keep
/// their semantic colours and survive narrow widths.
fn fit_activity_header_spans(
    arrow: &str,
    summary: &str,
    subject: Option<&str>,
    width: usize,
    body_style: Style,
) -> Vec<Span<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let mut body_parts: Vec<&str> = Vec::new();
    let mut tail_parts: Vec<(&str, Style)> = Vec::new();
    for part in summary.split(" · ") {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(style) = outcome_style(trimmed) {
            tail_parts.push((trimmed, style));
        } else {
            body_parts.push(trimmed);
        }
    }

    let tail_width: usize = tail_parts
        .iter()
        .enumerate()
        .map(|(idx, (part, _))| {
            let sep_w = if !body_parts.is_empty() || idx > 0 {
                " · ".width()
            } else {
                0
            };
            sep_w + part.width()
        })
        .sum();

    let mut spans: Vec<Span<'static>> = Vec::new();
    let arrow_w = arrow.width();
    if arrow_w >= width {
        return vec![Span::styled(activity_summary(arrow, width), muted())];
    }
    if !arrow.is_empty() {
        spans.push(Span::styled(arrow.to_owned(), muted()));
    }

    let after_arrow = width.saturating_sub(arrow_w);
    if tail_width >= after_arrow && !tail_parts.is_empty() {
        // Extremely narrow width: prioritize the outcome text itself.
        let tail_text = tail_parts
            .iter()
            .map(|(p, _)| *p)
            .collect::<Vec<_>>()
            .join(" · ");
        let tail_style = tail_parts[0].1;
        spans.push(Span::styled(
            activity_summary(&tail_text, after_arrow),
            tail_style,
        ));
        return spans;
    }

    let body_room = after_arrow.saturating_sub(tail_width);
    if !body_parts.is_empty() && body_room > 0 {
        let full_body = body_parts.join(" · ");
        if full_body.width() <= body_room {
            for (idx, part) in body_parts.iter().enumerate() {
                if idx > 0 {
                    spans.push(Span::styled(" · ", muted()));
                }
                spans.push(Span::styled((*part).to_owned(), body_style));
            }
        } else {
            let fitted = fit_summary_with_subject(&full_body, subject, body_room);
            for (idx, part) in fitted.split(" · ").enumerate() {
                if idx > 0 {
                    spans.push(Span::styled(" · ", muted()));
                }
                spans.push(Span::styled(part.to_owned(), body_style));
            }
        }
    }

    for (idx, (part, style)) in tail_parts.iter().enumerate() {
        if !body_parts.is_empty() || idx > 0 {
            spans.push(Span::styled(" · ", muted()));
        }
        spans.push(Span::styled((*part).to_owned(), *style));
    }

    spans
}

#[cfg(test)]
fn push_thinking(out: &mut Vec<Line<'static>>, text: &str, width: usize, expanded: bool) {
    push_thinking_state(out, text, width, expanded, None);
}

fn push_thinking_state(
    out: &mut Vec<Line<'static>>,
    text: &str,
    width: usize,
    expanded: bool,
    live: Option<StreamProgress>,
) {
    let available = rail_body_width(width) as usize;
    if expanded {
        let label = if live.is_some() {
            crate::i18n::t("chat.thinking")
        } else {
            crate::i18n::t("chat.thought")
        };
        let suffix = live.map(stream_progress_suffix).unwrap_or_default();
        let arrow = "▾ ";
        let mut header_spans = Vec::new();
        if arrow.width() + label.width() <= available {
            header_spans.push(Span::styled(arrow, muted()));
            header_spans.push(Span::styled(label.to_owned(), fg(theme::PRIMARY)));
            let room = available.saturating_sub(arrow.width() + label.width());
            if !suffix.is_empty() && room > 0 {
                header_spans.push(Span::styled(activity_summary(&suffix, room), muted()));
            }
        } else {
            header_spans.push(Span::styled(
                activity_summary(&format!("{arrow}{label}{suffix}"), available),
                fg(theme::PRIMARY),
            ));
        }
        push_railed(out, vec![Line::from(header_spans)], RailKind::Guide, width);

        let inner_width = inner_rail_body_width(width);
        let rendered = render_markdown_width(text, inner_width);
        let body: Vec<Line<'static>> = if rendered.is_empty() {
            text.lines()
                .map(|line| Line::styled(line.to_owned(), muted()))
                .collect()
        } else {
            rendered
                .into_iter()
                .map(|line| {
                    Line::from(
                        line.spans
                            .into_iter()
                            .map(|span| {
                                let style = quiet_markdown_style(span.style);
                                span.style(style)
                            })
                            .collect::<Vec<_>>(),
                    )
                })
                .collect()
        };
        push_inner_railed(out, body, width);
        return;
    }
    if let Some(progress) = live {
        let suffix = stream_progress_suffix(progress);
        let spans = fitted_live_status_spans(
            crate::i18n::t("chat.thinking"),
            fg(theme::PRIMARY),
            &suffix,
            available,
        );
        push_railed(out, vec![Line::from(spans)], RailKind::Guide, width);
        return;
    }
    // Completed thought: lavender label (`PRIMARY`) + muted one-line preview,
    // matching iCode's `ThinkingMessage` folded row.
    let arrow = "▸ ";
    let label = format!("{}:", crate::i18n::t("chat.thought"));
    let preview: String = text.chars().take(512).collect();
    let normalized = preview.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut spans = Vec::new();
    let head_width = arrow.width() + label.width();
    if head_width > available {
        spans.push(Span::styled(
            activity_summary(&format!("{arrow}{label}"), available),
            fg(theme::PRIMARY),
        ));
    } else {
        spans.push(Span::styled(arrow, muted()));
        spans.push(Span::styled(label, fg(theme::PRIMARY)));
        let rest = available.saturating_sub(head_width);
        if !normalized.is_empty() && rest > 1 {
            spans.push(Span::styled(
                format!(" {}", activity_summary(&normalized, rest - 1)),
                muted(),
            ));
        }
    }
    push_railed(out, vec![Line::from(spans)], RailKind::Guide, width);
}

fn push_activity_group(
    out: &mut Vec<Line<'static>>,
    group: &[&AiChatMessage],
    width: usize,
    expanded: bool,
    active: bool,
    workspace_root: Option<&std::path::Path>,
) {
    let available = rail_body_width(width) as usize;
    let arrow = if expanded { "▾ " } else { "▸ " };
    let header_line = if group.len() == 1 {
        let message = group[0];
        let (summary, subject) = crate::chat_state::external_summary_in(message, workspace_root);
        match message.reasoning_content.as_deref() {
            Some("completed") => Line::from(fit_activity_header_spans(
                arrow,
                &summary,
                subject.as_deref(),
                available,
                fg(theme::WARNING),
            )),
            Some("failed") => {
                let with_status = format!("{summary} · Failed");
                Line::from(fit_activity_header_spans(
                    arrow,
                    &with_status,
                    subject.as_deref(),
                    available,
                    fg(theme::WARNING),
                ))
            }
            Some("cancelled" | "canceled") => {
                let with_status = format!("{summary} · Interrupted");
                Line::from(fit_activity_header_spans(
                    arrow,
                    &with_status,
                    subject.as_deref(),
                    available,
                    muted(),
                ))
            }
            Some("in_progress") if active => {
                let spinner = format!("{} ", tool_spinner_frame());
                let room = available.saturating_sub(arrow.width() + spinner.width());
                let fitted = fit_summary_with_subject(&summary, subject.as_deref(), room);
                Line::from(vec![
                    Span::styled(arrow, muted()),
                    Span::styled(spinner, fg(theme::WARNING)),
                    Span::styled(fitted, fg(theme::WARNING)),
                ])
            }
            _ => {
                let tail = if active { "Pending" } else { "Unconfirmed" };
                let with_status = format!("{summary} · {tail}");
                Line::from(fit_activity_header_spans(
                    arrow,
                    &with_status,
                    subject.as_deref(),
                    available,
                    muted(),
                ))
            }
        }
    } else {
        let summary = crate::chat_state::process_summary(
            &group.iter().map(|m| (*m).clone()).collect::<Vec<_>>(),
        );
        Line::from(fit_activity_header_spans(
            arrow,
            &summary,
            None,
            available,
            fg(theme::WARNING),
        ))
    };

    push_railed(out, vec![header_line], RailKind::Guide, width);

    if !expanded {
        if active
            && group.len() > 1
            && let Some(message) = group.iter().rev().find(|m| {
                matches!(
                    m.reasoning_content.as_deref(),
                    Some("in_progress" | "pending")
                )
            })
        {
            let (running_summary, subject) =
                crate::chat_state::external_summary_in(message, workspace_root);
            let spinner = format!("  {} ", tool_spinner_frame());
            let room = available.saturating_sub(spinner.width());
            let fitted = fit_summary_with_subject(&running_summary, subject.as_deref(), room);
            push_railed(
                out,
                vec![Line::from(vec![
                    Span::styled(spinner, fg(theme::WARNING)),
                    Span::styled(fitted, muted()),
                ])],
                RailKind::Guide,
                width,
            );
        }
        return;
    }

    let mut body: Vec<Line<'static>> = Vec::new();
    let single = group.len() == 1;
    for msg in group {
        let (icon, status_tail, tint) = match msg.reasoning_content.as_deref() {
            Some("completed") => ("✓", None, theme::SUCCESS),
            Some("failed") => ("✗", Some(("failed", theme::ERROR)), theme::ERROR),
            Some("cancelled" | "canceled") => {
                ("■", Some(("interrupted", theme::WARNING)), theme::WARNING)
            }
            Some("in_progress") if active => (
                tool_spinner_frame(),
                Some(("running", theme::WARNING)),
                theme::WARNING,
            ),
            _ if !active => ("○", Some(("unconfirmed", theme::MUTED)), theme::MUTED),
            _ => ("○", Some(("pending", theme::MUTED)), theme::MUTED),
        };
        let (summary, _) = crate::chat_state::external_summary_in(msg, workspace_root);
        let details = crate::chat_state::external_tool_details(msg, workspace_root);

        if single && !details.fields.is_empty() {
            // Single structured tool: avoid repeating the header summary; show the
            // tool name + status and clean key-value parameter lines under the inner guide.
            let title = details.tool_name.as_deref().unwrap_or(summary.as_str());
            let mut top = vec![
                Span::styled(format!("{icon} "), fg(tint).add_modifier(Modifier::BOLD)),
                Span::styled(title.to_owned(), fg(theme::FG).add_modifier(Modifier::BOLD)),
            ];
            if let Some((label, color)) = status_tail {
                top.push(Span::styled(" · ", muted()));
                top.push(Span::styled(label, fg(color)));
            }
            body.push(Line::from(top));
            for (key, value) in &details.fields {
                body.push(Line::from(vec![
                    Span::styled(format!("  {key}: "), muted()),
                    Span::styled(value.clone(), fg(theme::FG)),
                ]));
            }
            for raw in &details.raw_lines {
                body.push(Line::styled(format!("  {raw}"), muted()));
            }
        } else if single {
            // Single unstructured tool: display the full untruncated content cleanly.
            let primary = details
                .raw_lines
                .first()
                .map(String::as_str)
                .unwrap_or(summary.as_str());
            let mut top = vec![
                Span::styled(format!("{icon} "), fg(tint).add_modifier(Modifier::BOLD)),
                Span::styled(primary.to_owned(), fg(theme::FG)),
            ];
            if let Some((label, color)) = status_tail {
                top.push(Span::styled(" · ", muted()));
                top.push(Span::styled(label, fg(color)));
            }
            body.push(Line::from(top));
            for extra in details.raw_lines.iter().skip(1) {
                body.push(Line::styled(format!("  {extra}"), muted()));
            }
        } else {
            // Multi-tool group: one crisp scannable row per call without redundant `Done`.
            let mut row = vec![
                Span::styled(format!("{icon} "), fg(tint).add_modifier(Modifier::BOLD)),
                Span::styled(summary.clone(), fg(theme::FG)),
            ];
            if let Some(name) = details.tool_name.as_deref()
                && !summary.contains(name)
            {
                row.push(Span::styled(format!(" · {name}"), muted()));
            }
            if let Some((label, color)) = status_tail {
                row.push(Span::styled(" · ", muted()));
                row.push(Span::styled(label, fg(color)));
            }
            body.push(Line::from(row));
            if msg.content.contains('\n') {
                for extra in &details.raw_lines {
                    body.push(Line::styled(format!("  {extra}"), muted()));
                }
            }
        }
    }
    push_inner_railed(out, body, width);
}

/// One status row per requested tool call, derived from the follow-up tool
/// messages and the pending-approval queue.
fn tool_call_line(
    app: &App,
    tc: &ToolCall,
    tool_results: &std::collections::HashMap<&str, bool>,
) -> Line<'static> {
    let agent = app.agent();
    let result_is_error = tool_results.get(tc.id.as_str()).copied();
    let is_pending = agent.status == AiStatus::AwaitingApproval
        && app
            .pending_agent_changes
            .iter()
            .any(|c| c.tool_call_id == tc.id);
    let (icon, color) = match result_is_error {
        Some(true) => ("✗", theme::ERROR),
        Some(false) => ("✓", theme::SUCCESS),
        None if is_pending => ("◆", theme::WARNING),
        None => (tool_spinner_frame(), theme::WARNING),
    };
    let summary = crate::chat_state::native_summary_in(tc, Some(app.project.root_dir.as_path()));
    let mut spans = vec![
        Span::styled(icon, fg(color).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {summary}"), muted()),
    ];
    if let Some(ms) = tc.execution_duration_ms {
        let duration = if ms >= 1000 {
            format!("{:.1}s", ms as f64 / 1000.0)
        } else {
            format!("{ms}ms")
        };
        spans.push(Span::styled(format!("  {duration}"), muted()));
    }
    Line::from(spans)
}

fn push_tool_result(out: &mut Vec<Line<'static>>, msg: &AiChatMessage, width: usize) {
    let is_error = msg.content.starts_with("Error:");
    let (icon, color) = if is_error {
        ("✗", theme::ERROR)
    } else {
        ("✓", theme::MUTED)
    };
    let tool_id = msg.tool_call_id.as_deref().unwrap_or("?");
    out.extend(wrap_line_to_width(
        Line::from(vec![
            Span::styled(QUIET_RAIL, fg(theme::BORDER)),
            Span::styled(icon, fg(color).add_modifier(Modifier::BOLD)),
            Span::styled(format!(" Tool ({tool_id})"), muted()),
        ]),
        width,
    ));

    // Tool output is supporting detail: default its text to the muted color
    // while keeping any explicit Markdown colors (code, headings).
    let indent = QUIET_RAIL.width() + TOOL_RESULT_INDENT.width();
    let body_width = width.saturating_sub(indent);
    let body = render_markdown_width(&msg.content, body_width.min(u16::MAX as usize) as u16);
    for line in body {
        for row in wrap_line_to_width(line, body_width) {
            let mut spans = vec![
                Span::styled(QUIET_RAIL, fg(theme::BORDER)),
                Span::raw(TOOL_RESULT_INDENT),
            ];
            spans.extend(row.spans.into_iter().map(|s| {
                let style = muted().patch(s.style);
                s.style(style)
            }));
            out.push(Line::from(spans));
        }
    }
}

fn push_pending_diff(out: &mut Vec<Line<'static>>, app: &App, width: usize, view_height: usize) {
    if app.agent().status != AiStatus::AwaitingApproval || app.pending_change_diffs.is_empty() {
        return;
    }
    let total = app.pending_change_diffs.len();
    let title = if total > 1 {
        format!("◆ Pending Change (1 of {total})")
    } else {
        "◆ Pending Change".to_string()
    };
    out.push(Line::default());
    out.extend(wrap_line_to_width(
        Line::from(vec![
            Span::raw("  "),
            Span::styled(title, fg(theme::WARNING).add_modifier(Modifier::BOLD)),
        ]),
        width,
    ));
    if let Some(diff) = app.pending_change_diffs.first() {
        let max_lines = view_height.saturating_sub(out.len()).clamp(3, 20);
        for dl in diff.iter().take(max_lines) {
            let (prefix, color) = match dl.kind {
                ChangeKind::Added => ("+", theme::SUCCESS),
                ChangeKind::Modified => ("~", theme::WARNING),
                ChangeKind::Deleted => ("-", theme::ERROR),
                ChangeKind::Unchanged => (" ", theme::MUTED),
            };
            out.extend(wrap_line_to_width(
                Line::styled(format!("    {prefix} {}", dl.text), fg(color)),
                width,
            ));
        }
    }
    out.push(Line::default());
}

/// Appends the pending ACP permission prompt, if the active agent has one.
/// Mirrors Zed's agent permission panel: a highlighted option list with
/// Enter to allow once, w to remember, and Esc to reject.
fn push_acp_permission_prompt(out: &mut Vec<Line<'static>>, app: &App, width: usize) {
    let Some(prompt) = app.agent().pending_acp_permission.as_ref() else {
        return;
    };
    out.push(Line::default());
    out.extend(wrap_line_to_width(
        Line::styled(
            crate::i18n::t("chat.permission.inline_title"),
            fg(theme::WARNING).add_modifier(Modifier::BOLD),
        ),
        width,
    ));
    for (index, option) in prompt.options.iter().enumerate() {
        let line = if index == prompt.selected {
            Line::from(format!("    ▶ {}", option.display_label())).style(selected_row())
        } else {
            Line::styled(format!("      {}", option.display_label()), fg(theme::FG))
        };
        out.extend(wrap_line_to_width(line, width));
    }
    out.extend(wrap_line_to_width(
        Line::styled(
            crate::i18n::t("chat.permission.hint"),
            muted().add_modifier(Modifier::ITALIC),
        ),
        width,
    ));
    out.push(Line::default());
}

/// Text for the one-row error status.
///
/// The failure detail lives on the thread itself, so localized status-bar
/// messages from unrelated actions can never replace or hide it.
fn chat_error_label(last_error: Option<&str>) -> String {
    last_error
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::i18n::t("status.ai_error_generic").to_string())
}

/// Renders the one-row status line: activity on the left, model tag on the right.
fn render_chat_status(frame: &mut Frame<'_>, app: &mut App, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if app.agent().task_interrupted() {
        let label = "[Continue task]";
        let button_width = (label.len() as u16).min(area.width);
        let button = Rect::new(area.right() - button_width, area.y, button_width, 1);
        frame.render_widget(
            Paragraph::new(Line::styled(
                label,
                fg(theme::WARNING).add_modifier(Modifier::BOLD),
            )),
            button,
        );
        app.clickable_regions.push(ClickableRegion::ActionButton {
            rect: button,
            action: crate::keymap::Action::AiContinueTask,
            modal: false,
        });
        let reason = app
            .agent()
            .last_finish_reason
            .as_deref()
            .unwrap_or("unknown");
        let status = match app.agent().last_stop_detail.as_deref() {
            Some(detail) => format!("Task interrupted ({reason}): {detail} · /retry"),
            None => format!("Task interrupted ({reason}) · /retry"),
        };
        frame.render_widget(
            Paragraph::new(Line::styled(status, fg(theme::WARNING))),
            Rect::new(
                area.x,
                area.y,
                area.width.saturating_sub(button_width + 1),
                1,
            ),
        );
        return;
    }
    let agent = app.agent();
    let thinking = agent.status == AiStatus::Waiting
        && (agent.partial_response().is_empty() || agent.effective_acp_controls().is_some());
    let status_text: String = match agent.status {
        AiStatus::Waiting if thinking => agent
            .tool_status
            .clone()
            .unwrap_or_else(|| "Teshi is thinking...".to_string()),
        AiStatus::AwaitingApproval => {
            if app.has_acp_permission_prompt() {
                crate::i18n::t("status.acp_agent_requests_permission_enter_to_allow_esc_to_reject")
                    .to_string()
            } else if matches!(app.generation_stage, GenerationStage::Confirming) {
                format!(
                    "◆ Changes pending — Press Y to accept, N to reject · {}",
                    app.generation_stage.label()
                )
            } else {
                "◆ Waiting for approval — Y/N".into()
            }
        }
        AiStatus::Error => chat_error_label(agent.last_error.as_deref()),
        AiStatus::Idle if agent.effective_is_connected() => "Ready".into(),
        AiStatus::Idle if agent.backend_selected => "Not connected · /agent".into(),
        AiStatus::Idle => "No agent selected · /agent".into(),
        _ => String::new(),
    };

    let mut left: Vec<Span<'static>> = Vec::new();
    match agent.status {
        AiStatus::Waiting if thinking => {
            left.push(Span::styled(
                thinking_pulse_frame(),
                fg(theme::ACCENT).add_modifier(Modifier::BOLD),
            ));
            left.push(Span::styled(format!(" {status_text}"), fg(theme::FG)));
        }
        AiStatus::AwaitingApproval => {
            left.push(Span::styled(status_text, fg(theme::WARNING)));
        }
        AiStatus::Error => {
            left.push(Span::styled(status_text, fg(theme::ERROR)));
            left.push(Span::styled("  Enter retry · Esc clear", muted()));
        }
        AiStatus::Idle => left.push(Span::styled(status_text, muted())),
        _ => {}
    }
    // Pipeline stage is redundant while approval text already names it.
    if !matches!(
        app.generation_stage,
        GenerationStage::Idle | GenerationStage::Complete
    ) && agent.status != AiStatus::AwaitingApproval
    {
        let sep = if left.is_empty() { "" } else { " · " };
        left.push(Span::styled(
            format!("{sep}{}", app.generation_stage.label()),
            muted(),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(left)), area);
}

/// Returns the slash-command filter text when suggestions should be shown.
fn slash_filter(app: &App, placement: ChatPlacement) -> Option<String> {
    (placement == ChatPlacement::Tab && app.slash_suggestion_active).then(|| {
        app.agent()
            .input
            .strip_prefix('/')
            .unwrap_or("")
            .to_lowercase()
    })
}

fn render_slash_suggestions(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    filtered: &[crate::app::SlashCommandSuggestion],
) {
    super::pointer_controls::render_slash_suggestions(frame, app, area, filtered);
}

/// Right-side Send/Queue/Stop button sizing.
///
/// Uses the full label when roomy (`inner_width >= widest + 17`, min 26),
/// steps down to a compact mobile button (`↵` / `+↵` / `■`) between 14 and
/// that threshold so phone screens keep a tappable Send/Stop control, and
/// hides only below 14 columns.
fn composer_button_layout(inner_width: u16) -> (u16, bool) {
    let widest_full = [
        crate::i18n::t("chat.composer.send"),
        crate::i18n::t("chat.composer.queue"),
        crate::i18n::t("chat.composer.stop"),
    ]
    .into_iter()
    .map(|label| label.width() as u16)
    .max()
    .unwrap_or(0);
    let full_reserve = widest_full.saturating_add(17).max(26);
    if widest_full > 0 && inner_width >= full_reserve {
        return (widest_full, false);
    }
    let widest_compact = [
        crate::i18n::t("chat.composer.send.compact"),
        crate::i18n::t("chat.composer.queue.compact"),
        crate::i18n::t("chat.composer.stop.compact"),
    ]
    .into_iter()
    .map(|label| label.width() as u16)
    .max()
    .unwrap_or(0);
    if widest_compact > 0 && inner_width >= widest_compact.saturating_add(8).max(14) {
        return (widest_compact, true);
    }
    (0, false)
}

fn composer_button_width(inner_width: u16) -> u16 {
    composer_button_layout(inner_width).0
}

/// Trigger chips and newline hint shown only while the draft text is empty.
fn composer_empty_trigger_labels(compact: bool) -> [(&'static str, crate::keymap::Action); 3] {
    if compact {
        [
            (" # ", crate::keymap::Action::AiSendChar('#')),
            (" $ ", crate::keymap::Action::AiSendChar('$')),
            (" / ", crate::keymap::Action::AiSendChar('/')),
        ]
    } else {
        [
            (
                crate::i18n::t("chat.composer.trigger.acp"),
                crate::keymap::Action::AiSendChar('#'),
            ),
            (
                crate::i18n::t("chat.composer.trigger.model"),
                crate::keymap::Action::AiSendChar('$'),
            ),
            (
                crate::i18n::t("chat.composer.trigger.slash"),
                crate::keymap::Action::AiSendChar('/'),
            ),
        ]
    }
}

/// Columns reserved on the empty first row for `#`/`$`/`/` chips and the newline hint.
///
/// The compact composer keeps only the short trigger chips. Other layouts
/// drop the newline hint and shorten the chip labels as space runs out.
fn composer_empty_affordance_width(
    inner_width: u16,
    button_width: u16,
    compact_composer: bool,
) -> (u16, bool, bool, bool) {
    let triggers = composer_empty_trigger_labels(false);
    let chip_gap = 2u16;
    let chips_width = triggers
        .iter()
        .map(|(label, _)| label.width() as u16)
        .sum::<u16>()
        .saturating_add(chip_gap.saturating_mul(triggers.len().saturating_sub(1) as u16));
    let newline = crate::i18n::t("chat.composer.newline_hint");
    let newline_width = newline.width() as u16;
    // › + one gap before the right cluster + optional gaps around newline/button.
    let base = 2u16 + u16::from(button_width > 0);
    let with_all =
        base + chips_width + 2 + newline_width + u16::from(button_width > 0) + button_width;
    if !compact_composer && inner_width >= with_all {
        return (chips_width + 2 + newline_width, true, false, true);
    }
    let with_chips = base + chips_width + u16::from(button_width > 0) + button_width;
    if !compact_composer && inner_width >= with_chips {
        return (chips_width, true, false, false);
    }
    let compact_triggers = composer_empty_trigger_labels(true);
    let compact_gap = 1u16;
    let compact_chips_w = compact_triggers
        .iter()
        .map(|(label, _)| label.width() as u16)
        .sum::<u16>()
        .saturating_add(
            compact_gap.saturating_mul(compact_triggers.len().saturating_sub(1) as u16),
        );
    let with_compact = base + compact_chips_w + u16::from(button_width > 0) + button_width;
    if inner_width >= with_compact {
        return (compact_chips_w, true, true, false);
    }
    (0, false, false, false)
}

fn composer_send_now_button_layout(
    inner_width: u16,
    primary_button_width: u16,
    busy_with_payload: bool,
) -> (u16, bool) {
    if !busy_with_payload || primary_button_width == 0 {
        return (0, false);
    }
    let full_w = crate::i18n::t("chat.composer.send_now").width() as u16;
    let full_needed = primary_button_width
        .saturating_add(1)
        .saturating_add(full_w)
        .saturating_add(14);
    if full_w > 0 && inner_width >= full_needed {
        return (full_w, false);
    }
    let compact_w = crate::i18n::t("chat.composer.send_now.compact").width() as u16;
    let compact_needed = primary_button_width
        .saturating_add(1)
        .saturating_add(compact_w)
        .saturating_add(8);
    if compact_w > 0 && inner_width >= compact_needed {
        return (compact_w, true);
    }
    (0, false)
}

fn composer_send_now_button_width(
    inner_width: u16,
    primary_button_width: u16,
    busy_with_payload: bool,
) -> u16 {
    composer_send_now_button_layout(inner_width, primary_button_width, busy_with_payload).0
}

/// Editing width for the current draft. An empty composer reserves columns for
/// the discovery chips / newline hint, while a busy composer with draft content
/// reserves room for the companion immediate-send button when width permits.
fn composer_text_width_for_state(
    outer_width: u16,
    empty: bool,
    busy_with_payload: bool,
    compact_composer: bool,
) -> u16 {
    let inner = outer_width.saturating_sub(2);
    let button_width = composer_button_width(inner);
    if empty {
        let (affordance_width, _, _, _) =
            composer_empty_affordance_width(inner, button_width, compact_composer);
        return inner
            .saturating_sub(2 + button_width + u16::from(button_width > 0) + affordance_width)
            .max(1);
    }
    let send_now_width = composer_send_now_button_width(inner, button_width, busy_with_payload);
    inner
        .saturating_sub(
            2 + button_width
                + u16::from(button_width > 0)
                + send_now_width
                + u16::from(send_now_width > 0),
        )
        .max(1)
}

/// Draws the empty-composer discovery row: muted placeholder, `#`/`$`/`/` chips,
/// and an optional newline hint before the Send button.
#[allow(clippy::too_many_arguments)]
fn render_empty_composer_affordances(
    frame: &mut Frame<'_>,
    app: &mut App,
    text_area: Rect,
    button_width: u16,
    show_chips: bool,
    compact_chips: bool,
    show_newline: bool,
    compact_composer: bool,
) {
    if text_area.width == 0 || text_area.height == 0 {
        return;
    }
    let mut cursor_x = text_area.right();
    if button_width > 0 {
        cursor_x = cursor_x.saturating_sub(button_width.saturating_add(1));
    }
    if show_newline {
        let newline = crate::i18n::t("chat.composer.newline_hint");
        let width = (newline.width() as u16).min(cursor_x.saturating_sub(text_area.x));
        if width > 0 {
            cursor_x = cursor_x.saturating_sub(width);
            let rect = Rect::new(cursor_x, text_area.y, width, 1);
            frame.render_widget(Paragraph::new(newline).style(muted()), rect);
            cursor_x = cursor_x.saturating_sub(2.min(cursor_x.saturating_sub(text_area.x)));
        }
    }
    if show_chips {
        let triggers = composer_empty_trigger_labels(compact_chips);
        let gap = if compact_chips { 1u16 } else { 2u16 };
        for (label, action) in triggers.iter().rev() {
            let width = (label.width() as u16).min(cursor_x.saturating_sub(text_area.x));
            if width == 0 {
                continue;
            }
            cursor_x = cursor_x.saturating_sub(width);
            let rect = Rect::new(cursor_x, text_area.y, width, 1);
            let hovered = app
                .mouse_position
                .is_some_and(|(mx, my)| rect.contains(ratatui::layout::Position::new(mx, my)));
            let style = if hovered {
                Style::default()
                    .fg(theme::PRIMARY)
                    .bg(theme::HOVER_BG)
                    .add_modifier(Modifier::BOLD)
            } else if compact_chips {
                Style::default().fg(theme::PRIMARY).bg(theme::CHAT_CHIP_BG)
            } else {
                muted()
            };
            frame.render_widget(Paragraph::new(*label).style(style), rect);
            app.clickable_regions.push(ClickableRegion::ActionButton {
                rect,
                action: action.clone(),
                modal: false,
            });
            cursor_x = cursor_x.saturating_sub(gap.min(cursor_x.saturating_sub(text_area.x)));
        }
    }
    let placeholder_budget = cursor_x.saturating_sub(text_area.x);
    if compact_composer || placeholder_budget == 0 {
        return;
    }
    let busy = matches!(
        app.agent().status,
        AiStatus::Waiting | AiStatus::AwaitingApproval
    );
    let placeholder_key = if busy {
        "chat.composer.placeholder.busy"
    } else {
        "chat.composer.placeholder"
    };
    let placeholder = super::truncate_str(
        crate::i18n::t(placeholder_key),
        usize::from(placeholder_budget),
    );
    if placeholder.is_empty() {
        return;
    }
    frame.render_widget(
        Paragraph::new(placeholder).style(muted()),
        Rect::new(text_area.x, text_area.y, placeholder_budget, 1),
    );
}

/// Label drawn on the composer toolbar for the selected conversation directory.
///
/// Unassigned conversations are not pinned to a member directory, so they run
/// in the currently open directory and pair the `Unspecified` tag with that
/// directory when width permits.
fn composer_dir_badge_text(app: &App, max_text: u16) -> Option<String> {
    if max_text == 0 {
        return None;
    }
    let is_unassigned = app
        .agents
        .get(app.selected_agent)
        .is_some_and(|agent| agent.unassigned_dir);
    let prefix = is_unassigned.then(|| crate::i18n::t("workspace.sidebar.unspecified"));
    let sep = " · ";
    let dir_budget = match prefix {
        Some(label) => {
            let remaining = usize::from(max_text).saturating_sub(label.width() + sep.width());
            if remaining < 4 {
                let short = super::truncate_str(label, usize::from(max_text));
                return (!short.is_empty()).then(|| format!(" {short} "));
            }
            remaining as u16
        }
        None => max_text,
    };
    let dir = app.agent_dir(app.selected_agent);
    let dir_name = super::middle_ellipsize_to_cols(&dir.to_string_lossy(), dir_budget);
    let raw_name = match prefix {
        Some(label) if !dir_name.is_empty() => format!("{label}{sep}{dir_name}"),
        Some(label) => label.to_string(),
        None => dir_name,
    };
    let short_name = super::truncate_str(&raw_name, usize::from(max_text));
    if short_name.is_empty() {
        None
    } else {
        Some(format!(" {short_name} "))
    }
}

/// Label and reserved columns for the right-aligned directory badge, computed once per frame.
fn composer_dir_badge_for_area(app: &App, area: Rect) -> Option<(String, u16)> {
    if area.width < 16 {
        return None;
    }
    // On narrow phone widths (< 60 cols), cap the directory badge to one third
    // of the toolbar so Agent, Model, and ACP Settings stay clickable on the left.
    // On wider toolbars, reserve enough left-side width so long paths (such as
    // Windows temp directories) neither collapse ACP status chips to `⋯`
    // (requires >= 32 cols) nor push out the native `· Ready` status.
    let max_text = if area.width < 60 {
        (area.width / 3).clamp(6, 14)
    } else {
        let min_controls = if area.width >= 84 { 54 } else { 32 };
        area.width
            .saturating_sub(min_controls + 3)
            .min(area.width / 2)
    };
    let label = composer_dir_badge_text(app, max_text)?;
    let width = (label.width() as u16).min(area.width.saturating_sub(8));
    (width > 0).then_some((label, width))
}

/// Draws the selected conversation's working directory on the right of the
/// composer toolbar. Unassigned chats prefix the path with `Unspecified · `.
///
/// Clicking opens the lightweight directory picker without replacing the
/// workspace or existing chat history.
fn render_composer_dir_badge(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    label: String,
    width: u16,
) {
    let x = area.right().saturating_sub(width).max(area.x);
    let rect = Rect::new(x, area.y, width, 1);
    let mut style = muted();
    if app
        .mouse_position
        .is_some_and(|(mx, my)| rect.contains(ratatui::layout::Position::new(mx, my)))
    {
        style = style.bg(theme::HOVER_BG).fg(theme::PRIMARY);
    }
    app.clickable_regions.push(ClickableRegion::ActionButton {
        rect,
        action: crate::keymap::Action::DirPickerOpen,
        modal: false,
    });
    frame.render_widget(Paragraph::new(label).style(style), rect);
}

fn render_chat_input(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    active: bool,
    compact_composer: bool,
    draft_attachments: &[(crate::chat_images::ImageMention, bool)],
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(fg(if active {
            theme::PRIMARY
        } else {
            theme::BORDER
        }));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let busy = matches!(
        app.agent().status,
        AiStatus::Waiting | AiStatus::AwaitingApproval
    );
    let has_payload = !app.agent().input.is_empty() || !app.agent().attached_contexts.is_empty();
    let (button_width, button_compact) = composer_button_layout(inner.width);
    let (send_now_width, send_now_compact) =
        composer_send_now_button_layout(inner.width, button_width, busy && has_payload);
    let draft_empty = app.agent().input.is_empty();
    let (affordance_width, show_trigger_chips, compact_trigger_chips, show_newline_hint) =
        if draft_empty {
            composer_empty_affordance_width(inner.width, button_width, compact_composer)
        } else {
            (0, false, false, false)
        };
    let text_width = composer_text_width_for_state(
        area.width,
        draft_empty,
        busy && has_payload,
        compact_composer,
    )
    .min(inner.width.saturating_sub(2));
    let text_x = inner.x + 2.min(inner.width);
    let text_area = Rect::new(text_x, inner.y, text_width, inner.height);
    // Register `ChatInput` before Send / trigger chips so reverse-order
    // hit-testing prefers those buttons over focusing the input underneath.
    app.clickable_regions.push(ClickableRegion::ChatInput {
        rect: Rect::new(
            area.x,
            area.y,
            area.width.saturating_sub(
                button_width
                    + u16::from(button_width > 0)
                    + send_now_width
                    + u16::from(send_now_width > 0)
                    + affordance_width
                    + u16::from(affordance_width > 0),
            ),
            area.height,
        ),
    });
    frame.render_widget(
        Paragraph::new("›").style(fg(if active { theme::ACCENT } else { theme::MUTED })),
        Rect::new(inner.x, inner.y, 1, 1),
    );
    app.composer_text_width = text_width;
    let draft_text = app.agent().input.text().to_string();
    let mut chips = paste_chips(app);
    chips.extend(image_chips(&draft_text, draft_attachments));
    let draft_cursor = app.agent().input.cursor();
    let draft_selection = app.agent().input.selection();
    let under_char = app.agent().input.chars().nth(draft_cursor);
    let wrapped_layout = input_layout(&draft_text, text_width);
    let (rows, cursor) = input_rows_from_layout(&draft_text, draft_cursor, &wrapped_layout, &chips);
    let scroll = cursor.0.saturating_sub(inner.height - 1);
    if draft_empty {
        // Empty discovery row: muted placeholder + `#`/`/` chips + newline hint.
        // Focus stays visible via the PRIMARY border and the block caret.
        let affordance_area = Rect::new(
            text_x,
            inner.y,
            inner
                .width
                .saturating_sub(2)
                .min(inner.right().saturating_sub(text_x)),
            1,
        );
        render_empty_composer_affordances(
            frame,
            app,
            affordance_area,
            button_width,
            show_trigger_chips,
            compact_trigger_chips,
            show_newline_hint,
            compact_composer,
        );
    } else {
        let display = Text::from(
            rows.into_iter()
                .skip(usize::from(scroll))
                .collect::<Vec<_>>(),
        );
        frame.render_widget(Paragraph::new(display), text_area);
    }
    if text_width > 0
        && let Some(selection) = draft_selection
    {
        paint_composer_selection(frame, text_area, &wrapped_layout.cells, selection, scroll);
    }
    app.chat_input_text_rect = Some((text_area, scroll));
    // Registered after the composer region so a click on a placeholder opens
    // the image instead of only focusing the input.
    for (rect, path) in attachment_hitboxes_from_mentions(
        &draft_text,
        draft_attachments,
        text_area,
        scroll,
        &wrapped_layout.cells,
    ) {
        app.clickable_regions.push(ClickableRegion::ActionButton {
            rect,
            action: crate::keymap::Action::OpenImageViewer(path),
            modal: false,
        });
    }
    if !chips.is_empty() {
        for (rect, number) in
            paste_hitboxes_with_cells(app, text_area, scroll, &wrapped_layout.cells)
        {
            app.clickable_regions.push(ClickableRegion::ActionButton {
                rect,
                action: crate::keymap::Action::OpenPastedText(number),
                modal: false,
            });
        }
    }
    if active && text_width > 0 && app.agent_title_rename.is_none() {
        let position = (text_x + cursor.1, inner.y + cursor.0 - scroll);
        paint_block_cursor(frame, text_area, position, under_char);
        // The hardware cursor stays at the caret so OS IME candidate windows
        // anchor to the typed text even when the terminal hides it.
        frame.set_cursor_position(position);
    }
    if button_width > 0 {
        let (label, action, tone) = if busy && !has_payload {
            (
                crate::i18n::t(if button_compact {
                    "chat.composer.stop.compact"
                } else {
                    "chat.composer.stop"
                }),
                crate::keymap::Action::AiCancel,
                theme::ActionTone::Danger,
            )
        } else if busy {
            (
                crate::i18n::t(if button_compact {
                    "chat.composer.queue.compact"
                } else {
                    "chat.composer.queue"
                }),
                crate::keymap::Action::AiSendMessage,
                theme::ActionTone::Warning,
            )
        } else if has_payload {
            (
                crate::i18n::t(if button_compact {
                    "chat.composer.send.compact"
                } else {
                    "chat.composer.send"
                }),
                crate::keymap::Action::AiSendMessage,
                theme::ActionTone::Success,
            )
        } else {
            (
                crate::i18n::t(if button_compact {
                    "chat.composer.send.compact"
                } else {
                    "chat.composer.send"
                }),
                crate::keymap::Action::AiFocusInput,
                theme::ActionTone::Primary,
            )
        };
        let button = Rect::new(
            inner.right() - button_width,
            inner.bottom() - 1,
            button_width,
            1,
        );
        let hovered = app
            .mouse_position
            .is_some_and(|(mx, my)| button.contains(ratatui::layout::Position::new(mx, my)));
        let button_focused = app.ai_composer_button_focused
            && (app.active_tab == crate::app::MainTab::Ai
                || (app.active_tab == crate::app::MainTab::MindMap
                    && app.mindmap_focus == crate::app::MindMapFocus::AiPanel));
        let (_, mut button_style) = theme::action_chip_styles(tone);
        if hovered || button_focused {
            button_style = match tone {
                theme::ActionTone::Danger => Style::default()
                    .fg(theme::CHIP_FG)
                    .bg(theme::ERROR)
                    .add_modifier(Modifier::BOLD),
                theme::ActionTone::Warning => Style::default()
                    .fg(theme::CHIP_FG)
                    .bg(theme::WARNING)
                    .add_modifier(Modifier::BOLD),
                theme::ActionTone::Success => Style::default()
                    .fg(theme::CHIP_FG)
                    .bg(theme::SUCCESS)
                    .add_modifier(Modifier::BOLD),
                _ => Style::default()
                    .fg(theme::CHIP_FG)
                    .bg(theme::PRIMARY)
                    .add_modifier(Modifier::BOLD),
            };
        }
        frame.render_widget(Paragraph::new(label).style(button_style), button);
        app.clickable_regions.push(ClickableRegion::ActionButton {
            rect: button,
            action,
            modal: false,
        });
        if send_now_width > 0 {
            let now_button = Rect::new(
                button.x.saturating_sub(send_now_width.saturating_add(1)),
                button.y,
                send_now_width,
                1,
            );
            let now_hovered = app.mouse_position.is_some_and(|(mx, my)| {
                now_button.contains(ratatui::layout::Position::new(mx, my))
            });
            let (_, mut now_style) = theme::action_chip_styles(theme::ActionTone::Danger);
            if now_hovered {
                now_style = Style::default()
                    .fg(theme::CHIP_FG)
                    .bg(theme::ERROR)
                    .add_modifier(Modifier::BOLD);
            }
            let now_label = crate::i18n::t(if send_now_compact {
                "chat.composer.send_now.compact"
            } else {
                "chat.composer.send_now"
            });
            frame.render_widget(Paragraph::new(now_label).style(now_style), now_button);
            app.clickable_regions.push(ClickableRegion::ActionButton {
                rect: now_button,
                action: crate::keymap::Action::AiSendImmediately,
                modal: false,
            });
        }
    }
}

/// Paints the composer selection before the block caret, so the caret remains
/// visible at the focused end.
fn paint_composer_selection(
    frame: &mut Frame<'_>,
    area: Rect,
    cells: &[(u16, u16, u16)],
    selection: std::ops::Range<usize>,
    scroll: u16,
) {
    let style = Style::default()
        .fg(theme::FG)
        .bg(theme::EDITOR_SELECTION_BG);
    paint_composer_range(frame, area, cells, selection, scroll, style);
}

fn paint_composer_range(
    frame: &mut Frame<'_>,
    area: Rect,
    cells: &[(u16, u16, u16)],
    range: std::ops::Range<usize>,
    scroll: u16,
    style: Style,
) {
    for &(row, column, cells) in cells.get(range).unwrap_or_default() {
        if cells == 0 || row < scroll {
            continue;
        }
        let y = area.y + row - scroll;
        if y >= area.bottom() {
            continue;
        }
        let start = area.x + column;
        let end = (start + cells).min(area.right());
        for x in start..end {
            frame.buffer_mut()[(x, y)].set_style(style);
        }
    }
}

/// Paints a solid block over the composer caret.
///
/// Many terminals draw the hardware cursor as a thin or invisible bar, which
/// leaves an empty focused composer indistinguishable from an idle one. The
/// block covers both cells of a wide character so it never splits a glyph.
fn paint_block_cursor(frame: &mut Frame<'_>, area: Rect, (x, y): (u16, u16), under: Option<char>) {
    let cells = under
        .filter(|ch| !ch.is_control())
        .and_then(UnicodeWidthChar::width)
        .unwrap_or(1)
        .max(1) as u16;
    let style = Style::default().fg(theme::CURSOR_FG).bg(theme::CURSOR_BG);
    let buffer = frame.buffer_mut();
    for column in x..x.saturating_add(cells).min(area.right()) {
        if area.contains((column, y).into()) {
            buffer[(column, y)].set_style(style);
        }
    }
}

/// Number of visual (wrapped) rows the input text occupies when rendered in a
/// widget of the given `width` (in columns).
fn visual_line_count_for_width(input: &str, width: u16) -> u16 {
    if width == 0 {
        return 1;
    }
    let width = usize::from(width);
    let mut rows: usize = 1;
    let mut column: usize = 0;
    for ch in input.chars() {
        if ch == '\n' {
            rows += 1;
            column = 0;
            continue;
        }
        let cells = if ch == '\t' {
            4 - (column % 4)
        } else if ch.is_control() {
            0
        } else {
            ch.width().unwrap_or(0)
        };
        if cells == 0 {
            continue;
        }
        if column > 0 && column + cells > width {
            rows += 1;
            column = 0;
        }
        column += cells;
    }
    rows.min(usize::from(u16::MAX)) as u16
}

/// Use the same cell wrapping for text and cursor, including trailing empty lines.
#[cfg_attr(not(test), allow(dead_code))]
fn input_rows(input: &str, cursor: usize, width: u16) -> (Vec<Line<'static>>, (u16, u16)) {
    input_rows_with(input, cursor, width, &[])
}

/// [`input_rows`], with `chips` — char ranges and the style to paint them —
/// rendered as styled spans inside their rows.
#[cfg_attr(not(test), allow(dead_code))]
fn input_rows_with(
    input: &str,
    cursor: usize,
    width: u16,
    chips: &[(std::ops::Range<usize>, Style)],
) -> (Vec<Line<'static>>, (u16, u16)) {
    let layout = input_layout(input, width);
    input_rows_from_layout(input, cursor, &layout, chips)
}

fn input_rows_from_layout(
    input: &str,
    cursor: usize,
    layout: &InputLayout,
    chips: &[(std::ops::Range<usize>, Style)],
) -> (Vec<Line<'static>>, (u16, u16)) {
    let position = layout
        .cells
        .get(cursor)
        .map_or(layout.end, |&(row, column, _)| (row, column));
    if chips.is_empty() {
        return (
            layout.rows.iter().cloned().map(Line::raw).collect(),
            position,
        );
    }
    // Wrapped rows hold no newline, and a wrap break never splits a char, so
    // the layout's per-char rows rebuild the same rows as styled runs.
    let mut rows: Vec<Vec<(char, Option<Style>)>> = vec![Vec::new(); layout.rows.len()];
    for (index, ch) in input.chars().enumerate() {
        if ch == '\n' {
            continue;
        }
        let (row, _, cells) = layout.cells[index];
        let style = chips
            .iter()
            .find(|(range, _)| range.contains(&index))
            .map(|(_, style)| *style);
        let row = usize::from(row).min(rows.len() - 1);
        if ch == '\t' {
            for _ in 0..cells {
                rows[row].push((' ', style));
            }
        } else if !ch.is_control() {
            rows[row].push((ch, style));
        }
    }
    let lines = rows
        .into_iter()
        .map(|chars| {
            let mut spans: Vec<Span<'static>> = Vec::new();
            let mut text = String::new();
            let mut current: Option<Style> = None;
            for (ch, style) in chars {
                if !text.is_empty() && style != current {
                    spans.push(styled_span(std::mem::take(&mut text), current));
                }
                current = style;
                text.push(ch);
            }
            if !text.is_empty() {
                spans.push(styled_span(text, current));
            }
            Line::from(spans)
        })
        .collect();
    (lines, position)
}

fn styled_span(text: String, style: Option<Style>) -> Span<'static> {
    match style {
        Some(style) => Span::styled(text, style),
        None => Span::raw(text),
    }
}

/// The draft's live folded pastes, as char ranges and the chip style.
fn paste_chips(app: &App) -> Vec<(std::ops::Range<usize>, Style)> {
    let agent = app.agent();
    let text = agent.input.text();
    let style = Style::default()
        .fg(theme::ACCENT)
        .add_modifier(Modifier::BOLD);
    crate::chat_pastes::placeholders(text, &agent.input_pastes)
        .into_iter()
        .map(|(range, _)| {
            (
                text[..range.start].chars().count()..text[..range.end].chars().count(),
                style,
            )
        })
        .collect()
}

/// The draft's `[Image #N]` placeholders, as char ranges and the chip style.
fn image_chips(
    text: &str,
    attachments: &[(crate::chat_images::ImageMention, bool)],
) -> Vec<(std::ops::Range<usize>, Style)> {
    if attachments.is_empty() {
        return Vec::new();
    }
    let style = Style::default()
        .fg(theme::ACCENT)
        .add_modifier(Modifier::BOLD);
    crate::chat_images::placeholders(text)
        .into_iter()
        .filter(|(range, _)| {
            attachments
                .iter()
                .any(|(mention, _)| mention.range == *range)
        })
        .map(|(range, _)| {
            (
                text[..range.start].chars().count()..text[..range.end].chars().count(),
                style,
            )
        })
        .collect()
}

/// Composer text wrapped into display rows.
struct InputLayout {
    rows: Vec<String>,
    /// `(row, column, cells)` of every character, in char order.
    cells: Vec<(u16, u16, u16)>,
    /// Position just past the last character.
    end: (u16, u16),
}

fn input_layout(input: &str, width: u16) -> InputLayout {
    let width = usize::from(width.max(1));
    let mut rows = vec![String::new()];
    let mut column = 0;
    let mut positions = Vec::new();
    let row_index = |rows: &Vec<String>| (rows.len() - 1).min(usize::from(u16::MAX)) as u16;
    for ch in input.chars() {
        let cells = if ch == '\t' {
            4 - column % 4
        } else {
            ch.width().unwrap_or(0).min(width)
        };
        if ch != '\n' && column + cells > width {
            rows.push(String::new());
            column = 0;
        }
        positions.push((row_index(&rows), column as u16, cells as u16));
        if ch == '\n' {
            rows.push(String::new());
            column = 0;
        } else {
            if let Some(row) = rows.last_mut() {
                if ch == '\t' {
                    row.push_str(&" ".repeat(cells));
                } else if !ch.is_control() {
                    row.push(ch);
                }
            }
            column += cells;
            if column == width {
                rows.push(String::new());
                column = 0;
            }
        }
    }
    InputLayout {
        end: (row_index(&rows), column as u16),
        rows,
        cells: positions,
    }
}

/// Cell rectangles of each draft image in the visible composer rows.
///
/// `scroll` is the first visible row. A placeholder that wraps gets one
/// rectangle per row it touches.
#[cfg(test)]
fn attachment_hitboxes(app: &App, text_area: Rect, scroll: u16) -> Vec<(Rect, std::path::PathBuf)> {
    let cells = input_layout(app.agent().input.text(), text_area.width).cells;
    attachment_hitboxes_with_cells(app, text_area, scroll, &cells)
}

#[cfg(test)]
fn paste_hitboxes(app: &App, text_area: Rect, scroll: u16) -> Vec<(Rect, usize)> {
    let cells = input_layout(app.agent().input.text(), text_area.width).cells;
    paste_hitboxes_with_cells(app, text_area, scroll, &cells)
}

#[cfg(test)]
fn attachment_hitboxes_with_cells(
    app: &App,
    text_area: Rect,
    scroll: u16,
    cells: &[(u16, u16, u16)],
) -> Vec<(Rect, std::path::PathBuf)> {
    let agent = app.agent();
    let attachments: Vec<(crate::chat_images::ImageMention, bool)> =
        crate::chat_images::draft_attachments(
            &agent.input,
            &agent.input_images,
            &app.project.root_dir,
        )
        .into_iter()
        .map(|mention| {
            let exists = mention.path.is_file();
            (mention, exists)
        })
        .collect();
    attachment_hitboxes_from_mentions(agent.input.text(), &attachments, text_area, scroll, cells)
}

fn attachment_hitboxes_from_mentions(
    input: &str,
    attachments: &[(crate::chat_images::ImageMention, bool)],
    text_area: Rect,
    scroll: u16,
    cells: &[(u16, u16, u16)],
) -> Vec<(Rect, std::path::PathBuf)> {
    if attachments.is_empty() {
        return Vec::new();
    }
    let mut hitboxes = Vec::new();
    for (mention, exists) in attachments {
        if !*exists {
            continue;
        }
        let start = input[..mention.range.start].chars().count();
        let end = input[..mention.range.end].chars().count();
        let mut spans: Vec<(u16, u16, u16)> = Vec::new();
        for &(row, column, width) in cells.get(start..end).unwrap_or_default() {
            match spans.last_mut() {
                Some((last_row, _, right)) if *last_row == row => *right = column + width,
                _ => spans.push((row, column, column + width)),
            }
        }
        for (row, left, right) in spans {
            if row < scroll || row - scroll >= text_area.height {
                continue;
            }
            let rect = Rect::new(
                text_area.x + left,
                text_area.y + row - scroll,
                right.saturating_sub(left),
                1,
            )
            .intersection(text_area);
            if !rect.is_empty() {
                hitboxes.push((rect, mention.path.clone()));
            }
        }
    }
    hitboxes
}

/// Cell rectangles of each live folded paste in the visible composer rows.
///
/// `scroll` is the first visible row. A label that wraps gets one rectangle
/// per row it touches, as an image placeholder does.
fn paste_hitboxes_with_cells(
    app: &App,
    text_area: Rect,
    scroll: u16,
    cells: &[(u16, u16, u16)],
) -> Vec<(Rect, usize)> {
    let agent = app.agent();
    let text = agent.input.text();
    let labels = crate::chat_pastes::placeholders(text, &agent.input_pastes);
    if labels.is_empty() {
        return Vec::new();
    }
    let mut hitboxes = Vec::new();
    for (range, number) in labels {
        let start = text[..range.start].chars().count();
        let end = text[..range.end].chars().count();
        let mut spans: Vec<(u16, u16, u16)> = Vec::new();
        for &(row, column, width) in cells.get(start..end).unwrap_or_default() {
            match spans.last_mut() {
                Some((last_row, _, right)) if *last_row == row => *right = column + width,
                _ => spans.push((row, column, column + width)),
            }
        }
        for (row, left, right) in spans {
            if row < scroll || row - scroll >= text_area.height {
                continue;
            }
            let rect = Rect::new(
                text_area.x + left,
                text_area.y + row - scroll,
                right.saturating_sub(left),
                1,
            )
            .intersection(text_area);
            if !rect.is_empty() {
                hitboxes.push((rect, number));
            }
        }
    }
    hitboxes
}

/// Compute the insertion position using the input renderer's cell wrapping.
#[cfg(test)]
fn visual_cursor_pos(input: &str, cursor_char_idx: usize, width: u16) -> (u16, u16) {
    if width == 0 {
        return (0, 0);
    }
    input_rows(input, cursor_char_idx, width).1
}

/// A preferred whitespace break must leave at least this many cells on the row.
///
/// Rows that open with a short badge or bullet (`✓ `, `- `) are often followed
/// by content with no interior whitespace, such as a CJK title. Breaking at that
/// first space stranded the badge on a row of its own, so a break point is only
/// taken once the row already carries real content.
const MIN_PREFERRED_BREAK_COLUMNS: usize = 4;

/// Wraps one styled line into rows no wider than `width` display cells.
///
/// Breaks after the last whitespace when possible and hard-breaks otherwise,
/// measuring with `unicode-width` so double-width CJK characters are never
/// split. A whitespace break is only preferred once the row holds at least
/// [`MIN_PREFERRED_BREAK_COLUMNS`] cells, so a leading badge or bullet stays
/// attached to its content. The line's own style is folded into each span, and
/// lines whose style sets a background are padded to `width` so block surfaces
/// stay rectangular. A `width` of `0` returns the line unchanged.
pub(crate) fn wrap_line_to_width(mut line: Line<'static>, width: usize) -> Vec<Line<'static>> {
    if width == 0 {
        return vec![line];
    }
    let line_style = line.style;
    let pad_style = line_style.bg.is_some().then_some(line_style);
    // Fast path: when the whole line already fits within `width`, fold
    // `line_style` into existing spans without exploding into `Vec<(char, Style)>`.
    let line_w = line.width();
    if line_w <= width {
        if line_style != Style::default() {
            for span in &mut line.spans {
                span.style = line_style.patch(span.style);
            }
            line.style = Style::default();
        }
        if let Some(style) = pad_style
            && line_w < width
        {
            line.spans
                .push(Span::styled(theme::spaces_cow(width - line_w), style));
        }
        return vec![line];
    }
    let cells: Vec<(char, Style)> = line
        .spans
        .iter()
        .flat_map(|span| {
            let style = line_style.patch(span.style);
            span.content.chars().map(move |c| (c, style))
        })
        .collect();

    let cell_width = |c: char| c.width().unwrap_or(0);
    let mut rows: Vec<Vec<(char, Style)>> = Vec::new();
    let mut row: Vec<(char, Style)> = Vec::new();
    let mut row_width = 0usize;
    // Index just past the last whitespace in `row`: the preferred break point.
    let mut break_at: Option<usize> = None;

    for (c, style) in cells {
        let w = cell_width(c);
        // Overflowing whitespace hangs off the row end instead of starting
        // the next row with a stray space; render clipping hides it.
        if c.is_whitespace() && row_width + w > width {
            row.push((c, style));
            row_width += w;
            if row_width >= MIN_PREFERRED_BREAK_COLUMNS {
                break_at = Some(row.len());
            }
            continue;
        }
        while row_width + w > width && !row.is_empty() {
            let split = break_at.take().unwrap_or(row.len());
            let rest = row.split_off(split);
            rows.push(std::mem::replace(&mut row, rest));
            row_width = row.iter().map(|&(c, _)| cell_width(c)).sum();
        }
        row.push((c, style));
        row_width += w;
        if c.is_whitespace() && row_width >= MIN_PREFERRED_BREAK_COLUMNS {
            break_at = Some(row.len());
        }
    }
    rows.push(row);

    rows.into_iter()
        .map(|cells| build_row(cells, width, pad_style))
        .collect()
}

/// Merges runs of equally styled cells back into spans.
fn build_row(cells: Vec<(char, Style)>, width: usize, pad_style: Option<Style>) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut current: Option<Style> = None;
    let mut used = 0usize;
    for (c, style) in cells {
        used += c.width().unwrap_or(0);
        if current.is_some_and(|s| s != style) {
            spans.push(Span::styled(
                std::mem::take(&mut buf),
                current.unwrap_or_default(),
            ));
        }
        current = Some(style);
        buf.push(c);
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, current.unwrap_or_default()));
    }
    if let Some(style) = pad_style
        && used < width
    {
        spans.push(Span::styled(theme::spaces_cow(width - used), style));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    #[test]
    fn incremental_streaming_partial_matches_cold_full_render() {
        let chunks = [
            "### Heading One\n\n",
            "First paragraph with **bold** and `code` tokens.\n\n",
            "- Bullet A\n- Bullet B\n\n",
            "```rust\nfn demo() -> usize {\n    42\n}\n```\n\n",
            "Closing paragraph after fence with *emphasis*.",
        ];
        let full_text: String = chunks.concat();

        // Stream chunk by chunk with warm incremental cache.
        let (mut streaming_app, _p1, _s1) = activity_test_app();
        streaming_app.agents[0].status = AiStatus::Waiting;
        streaming_app.agents[0].activity_details_expanded = true;
        streaming_app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "explain", None));
        let mut last_proj = None;
        for chunk in chunks {
            streaming_app.agents[0]
                .partial_response_mut()
                .push_str(chunk);
            last_proj = Some(build_chat_projection(
                &streaming_app,
                80,
                30,
                ChatPlacement::Tab,
            ));
        }
        let incremental_lines: Vec<String> = last_proj
            .unwrap()
            .lines
            .iter()
            .map(|r| line_text(&r.line))
            .collect();

        // Render complete text cold in one shot.
        let (mut cold_app, _p2, _s2) = activity_test_app();
        cold_app.agents[0].status = AiStatus::Waiting;
        cold_app.agents[0].activity_details_expanded = true;
        cold_app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "explain", None));
        *cold_app.agents[0].partial_response_mut() = full_text;
        let cold_proj = build_chat_projection(&cold_app, 80, 30, ChatPlacement::Tab);
        let cold_lines: Vec<String> = cold_proj.lines.iter().map(|r| line_text(&r.line)).collect();

        assert_eq!(incremental_lines, cold_lines);
    }

    #[test]
    fn streaming_mermaid_replaces_source_when_the_fence_closes() {
        let (mut app, _project, _settings) = activity_test_app();
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0].activity_details_expanded = true;
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "diagram", None));
        app.agents[0]
            .partial_response_mut()
            .push_str("```mermaid\ngraph LR\nA --> B\n");
        let open = build_chat_projection(&app, 80, 30, ChatPlacement::Tab);
        assert!(
            open.blocks
                .find(usize::MAX)
                .unwrap()
                .text
                .contains("A --> B")
        );

        app.agents[0].partial_response_mut().push_str("```\n\nDone");
        let closed = build_chat_projection(&app, 80, 30, ChatPlacement::Tab);
        let text = &closed.blocks.find(usize::MAX).unwrap().text;
        assert!(text.contains("│ A │") && text.contains("│ B │"), "{text}");
        assert!(!text.contains("A --> B"));
        assert!(text.contains("Done"));
    }

    #[test]
    fn test_closing_agent_tab_invalidates_chat_projection_cache() {
        let (mut app, _p, _s) = activity_test_app();
        app.agents[0].messages_mut().extend([
            message(AiRole::User, "Alpha question", None),
            message(AiRole::Assistant, "Alpha answer", None),
        ]);
        app.agents[0].chat.revision = 0;
        app.agents[0].chat.messages_revision = 0;

        let next_id = app.next_agent_id;
        app.next_agent_id += 1;
        let mut second = crate::app::AgentThread::new_with_backend(
            next_id,
            "Beta",
            teshi_agent::backend::AgentBackendKind::Native,
        );
        second.messages_mut().extend([
            message(AiRole::User, "Beta question", None),
            message(AiRole::Assistant, "Beta answer", None),
        ]);
        second.chat.revision = 0;
        second.chat.messages_revision = 0;
        app.agents.push(second);
        app.selected_agent = 0;

        let before = build_chat_projection(&app, 80, 30, ChatPlacement::Tab);
        let before_text: String = before
            .lines
            .iter()
            .map(|r| line_text(&r.line))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(before_text.contains("Alpha answer"));

        // Closing agent 0 shifts agent 1 into index 0 while selected_agent stays 0.
        app.agents.remove(0);
        app.selected_agent = 0;

        let after = build_chat_projection(&app, 80, 30, ChatPlacement::Tab);
        let after_text: String = after
            .lines
            .iter()
            .map(|r| line_text(&r.line))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            after_text.contains("Beta answer"),
            "expected shifted agent transcript, got:\n{after_text}"
        );
        assert!(
            !after_text.contains("Alpha answer"),
            "stale closed-agent transcript leaked from cache:\n{after_text}"
        );
    }

    #[test]
    fn test_live_streaming_bridges_quiet_rail_after_active_turn_header() {
        let (mut app, _p, _s) = activity_test_app();
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0].activity_details_expanded = true;
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "explain", None));
        *app.agents[0].partial_response_mut() = "Streaming reply body".into();

        let proj = build_chat_projection(&app, 80, 30, ChatPlacement::Tab);
        let rows: Vec<String> = proj.lines.iter().map(|r| line_text(&r.line)).collect();
        let header_idx = rows
            .iter()
            .position(|line| line.contains('▾'))
            .expect("expanded active turn header should render");
        let reply_idx = rows
            .iter()
            .position(|line| line.contains("Streaming reply body"))
            .expect("streaming reply body should render");
        assert!(reply_idx > header_idx + 1);
        for (idx, row) in proj
            .lines
            .iter()
            .enumerate()
            .take(reply_idx)
            .skip(header_idx)
        {
            assert!(
                starts_with_agent_rail(row),
                "broken guide rail at row {idx} between turn header ({header_idx}) and reply ({reply_idx}):\n{}",
                rows.join("\n")
            );
        }
    }

    #[test]
    fn test_incremental_streaming_preserves_paragraph_breaks_and_leading_blanks_in_selection() {
        // Case A: leading blank lines before first text chunk.
        let (mut leading_app, _p1, _s1) = activity_test_app();
        leading_app.agents[0].status = AiStatus::Waiting;
        leading_app.agents[0].activity_details_expanded = true;
        leading_app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "hi", None));
        let mut inc_proj = None;
        for chunk in ["\n\n", "Hello world"] {
            leading_app.agents[0].partial_response_mut().push_str(chunk);
            inc_proj = Some(build_chat_projection(
                &leading_app,
                80,
                30,
                ChatPlacement::Tab,
            ));
        }
        let inc_proj = inc_proj.unwrap();

        let (mut cold_leading_app, _p2, _s2) = activity_test_app();
        cold_leading_app.agents[0].status = AiStatus::Waiting;
        cold_leading_app.agents[0].activity_details_expanded = true;
        cold_leading_app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "hi", None));
        *cold_leading_app.agents[0].partial_response_mut() = "\n\nHello world".into();
        let cold_leading = build_chat_projection(&cold_leading_app, 80, 30, ChatPlacement::Tab);

        let inc_lines: Vec<String> = inc_proj.lines.iter().map(|r| line_text(&r.line)).collect();
        let role_idx = inc_lines
            .iter()
            .position(|line| line.contains("Teshi"))
            .expect("assistant role header should render");
        let hello_idx = inc_lines
            .iter()
            .position(|line| line.contains("Hello world"))
            .expect("rendered Hello world row");
        assert_eq!(
            hello_idx,
            role_idx + 1,
            "leading blank lines must not insert a blank row after the role header:\n{}",
            inc_lines.join("\n")
        );

        let source = inc_proj.lines[hello_idx]
            .source
            .as_ref()
            .expect("Hello world row must be selectable");
        let anchor = inc_proj
            .anchor_at(hello_idx, source.display_start)
            .expect("start anchor");
        let focus = inc_proj
            .anchor_at(hello_idx, source.display_end)
            .expect("end anchor");
        let copied = inc_proj
            .selected_text(ChatSelection {
                agent_id: leading_app.agents[0].id,
                anchor,
                focus,
            })
            .expect("selection should resolve");
        assert_eq!(
            copied, "Hello world",
            "leading blank lines shifted selection offset in ChatBlock.text"
        );

        // Case B: multiple paragraphs preserve blank line separators in block text
        // (matching `plain_markdown_text` used by finalized messages).
        let (mut para_app, _p3, _s3) = activity_test_app();
        para_app.agents[0].status = AiStatus::Waiting;
        para_app.agents[0].activity_details_expanded = true;
        para_app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "paragraphs", None));
        let mut para_proj = None;
        for chunk in ["First paragraph.\n\n", "Second paragraph."] {
            para_app.agents[0].partial_response_mut().push_str(chunk);
            para_proj = Some(build_chat_projection(&para_app, 80, 30, ChatPlacement::Tab));
        }
        let para_proj = para_proj.unwrap();

        let inc_block = para_proj
            .blocks
            .find(usize::MAX)
            .expect("streaming block exists");
        let expected_plain = plain_markdown_text("First paragraph.\n\nSecond paragraph.");
        assert_eq!(
            inc_block.text.as_str(),
            expected_plain.as_str(),
            "incremental streaming block text must preserve paragraph blank lines"
        );
        let _ = cold_leading;
    }

    fn message(role: AiRole, content: &str, source: Option<&str>) -> AiChatMessage {
        AiChatMessage {
            role,
            content: content.into(),
            source: source.map(str::to_owned),
            reasoning_content: None,
            tool_calls: None,
            tool_call_id: None,
            activity: None,
            timestamp_ms: None,
        }
    }

    #[test]
    fn test_queue_summary_clips_the_preview_before_the_resume_hint() {
        let hint = "send a message to resume";
        let full = queue_summary(1, "KEEP_THIS_FOLLOWUP", hint, 200);
        assert_eq!(
            full,
            "Queued 1: KEEP_THIS_FOLLOWUP · /unqueue to edit · send a message to resume"
        );
        let narrow = queue_summary(1, "KEEP_THIS_FOLLOWUP", hint, 60);
        assert!(narrow.ends_with(hint), "hint survives: {narrow}");
        assert!(narrow.starts_with("Queued 1: KE"), "{narrow}");
        assert!(narrow.contains('…'), "preview is clipped: {narrow}");
        assert!(narrow.width() <= 60, "{narrow}");
        let tiny = queue_summary(1, "KEEP_THIS_FOLLOWUP", hint, 20);
        assert_eq!(tiny.width(), 20, "too narrow for the hints: {tiny}");
        assert!(tiny.starts_with("Queued 1:"), "{tiny}");
    }

    #[test]
    fn chat_error_label_keeps_the_recorded_failure() {
        assert_eq!(
            chat_error_label(Some("  AI 错误：ACP prompt failed: rate limit  ")),
            "AI 错误：ACP prompt failed: rate limit"
        );
        assert_eq!(
            chat_error_label(Some("AI backend unavailable: connection reset")),
            "AI backend unavailable: connection reset"
        );
        let generic = crate::i18n::t("status.ai_error_generic");
        assert_eq!(chat_error_label(None), generic);
        assert_eq!(chat_error_label(Some("   ")), generic);
    }

    #[test]
    fn error_row_shows_agent_error_detail_in_both_locales() {
        use ratatui::{Terminal, backend::TestBackend};
        let previous = crate::i18n::effective_locale();
        for locale in [
            teshi_engine::EffectiveUiLocale::En,
            teshi_engine::EffectiveUiLocale::ZhCn,
        ] {
            crate::i18n::set_effective_locale(locale);
            let (mut app, _project, _store) = activity_test_app();
            app.active_tab = crate::app::MainTab::Ai;
            let detail = "You've hit your usage limit.";
            let display =
                crate::i18n::fill(crate::i18n::t("status.ai_error"), &[("error", detail)]);
            app.status = "Switched to model: grok-4.7".into();
            app.agents[0].set_ai_error(display);
            // Avoid the empty-chat welcome hint, which legitimately mentions
            // TESHI_LLM_API_KEY when no model is configured.
            app.agents[0]
                .messages_mut()
                .push(message(AiRole::User, "hello", None));
            let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
            let buffer = terminal
                .draw(|frame| crate::ui::render(frame, &mut app))
                .unwrap()
                .buffer
                .clone();
            let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            assert!(text.contains("usage limit"), "{locale:?}: {text}");
            assert!(
                !text.contains("TESHI_LLM_API_KEY"),
                "{locale:?} must not fall back to the API-key hint: {text}"
            );
        }
        crate::i18n::set_effective_locale(previous);
    }

    #[test]
    fn expanded_tool_titles_are_selectable_below_the_toggle_header() {
        let (mut app, _project, _store) = activity_test_app();
        let mut tool = message(AiRole::Assistant, "READ_PROJECT_TOOL", Some("acp_activity"));
        tool.reasoning_content = Some("completed".into());
        app.agents[0].activity_details_expanded = true;
        app.agents[0].messages_mut().push(tool);

        let projection = build_chat_projection(&app, 80, 40, ChatPlacement::Tab);
        let rows: Vec<_> = projection
            .lines
            .iter()
            .filter(|row| line_text(&row.line).contains("READ_PROJECT_TOOL"))
            .collect();
        assert_eq!(rows.len(), 2, "expected a header and a detail row");
        assert!(
            rows[0].action.is_some() && rows[0].source.is_none(),
            "the header toggles the group instead of starting a selection"
        );
        assert!(
            rows[1].source.is_some(),
            "the detail row carries the copyable title"
        );
    }

    #[test]
    fn test_sent_image_rows_open_the_full_screen_viewer() {
        let (mut app, project, _store) = activity_test_app();
        let shown = project.path().join("shown.png");
        image::RgbaImage::from_pixel(4, 2, image::Rgba([1, 2, 3, 255]))
            .save(&shown)
            .unwrap();
        let content = format!("look @{} and @missing.png", shown.display());
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, &content, None));

        let projection = build_chat_projection(&app, 80, 40, ChatPlacement::Tab);
        let action_for = |name: &str| {
            projection
                .lines
                .iter()
                .find(|row| line_text(&row.line).contains(name))
                .map(|row| row.action.clone())
        };
        assert_eq!(
            action_for("shown.png"),
            Some(Some(crate::keymap::Action::OpenImageViewer(shown.clone()))),
            "the label row opens the viewer"
        );
        assert_eq!(
            action_for("missing.png · file not found"),
            Some(None),
            "a missing file has nothing to open"
        );
        assert!(crate::app::is_chat_inline_control(
            &crate::keymap::Action::OpenImageViewer(shown)
        ));
    }

    #[test]
    fn test_assistant_markdown_and_path_images_open_the_viewer() {
        let (mut app, project, _store) = activity_test_app();
        let shown = project.path().join("shown.png");
        image::RgbaImage::from_pixel(4, 2, image::Rgba([1, 2, 3, 255]))
            .save(&shown)
            .unwrap();
        let content = format!(
            "here ![shot]({})\n```\n@/assets/logo.png\n```\nand @missing.png",
            shown.display()
        );
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::Assistant, &content, None));

        let projection = build_chat_projection(&app, 80, 40, ChatPlacement::Tab);
        let labels: Vec<String> = projection
            .lines
            .iter()
            .filter_map(|row| {
                let text = line_text(&row.line);
                text.contains("▣").then_some(text)
            })
            .collect();
        assert_eq!(labels.len(), 1, "{labels:?}");
        assert!(labels[0].contains("shown.png"), "{labels:?}");
        assert!(
            projection.lines.iter().any(|row| {
                row.action == Some(crate::keymap::Action::OpenImageViewer(shown.clone()))
            }),
            "the markdown image opens the viewer"
        );
        assert!(
            labels.iter().all(|label| !label.contains("missing.png")),
            "a missing assistant path is not drawn as an image: {labels:?}"
        );
        assert!(
            projection
                .lines
                .iter()
                .any(|row| line_text(&row.line).contains("@/assets/logo.png")),
            "fenced aliases stay in the sample"
        );
    }

    #[test]
    fn test_hovering_an_image_row_leaves_the_pixel_cells_untouched() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        let shown = project.path().join("shown.png");
        image::RgbaImage::from_pixel(200, 80, image::Rgba([1, 2, 3, 255]))
            .save(&shown)
            .unwrap();
        let mut picker = ratatui_image::picker::Picker::from_fontsize((10, 20));
        picker.set_protocol_type(ratatui_image::picker::ProtocolType::Sixel);
        app.inline_images.set_picker(Some(picker));
        app.agents[0].messages_mut().push(message(
            AiRole::User,
            &format!("look @{}", shown.display()),
            None,
        ));
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let mut draw = |app: &mut App| {
            app.inline_images.begin_frame();
            terminal
                .draw(|frame| crate::ui::render(frame, app))
                .unwrap()
                .buffer
                .clone()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let area = loop {
            draw(&mut app);
            app.inline_images.poll();
            if let Some(area) = app.inline_images.pixel_areas().next() {
                break area;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the image never decoded"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let idle = draw(&mut app);

        app.mouse_position = Some((area.x, area.y));
        let hovered = draw(&mut app);

        assert!(
            area.positions().all(|cell| idle[cell] == hovered[cell]),
            "the hover tint must not touch cells under the pixels"
        );
        let beside = ratatui::layout::Position::new(area.right(), area.y);
        assert_ne!(
            idle[beside].bg, hovered[beside].bg,
            "the rest of the hovered row still answers the pointer"
        );
    }

    #[test]
    fn test_sent_image_message_renders_closed_placeholder_and_scoped_label() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        let shown = project.path().join("shown.png");
        image::RgbaImage::from_pixel(4, 2, image::Rgba([1, 2, 3, 255]))
            .save(&shown)
            .unwrap();
        app.agents[0].messages_mut().push(message(
            AiRole::User,
            &format!("@{} 这是什么情况? `[Image #1]`", shown.display()),
            None,
        ));

        let projection = build_chat_projection(&app, 80, 40, ChatPlacement::Tab);
        let texts: Vec<String> = projection
            .lines
            .iter()
            .map(|row| line_text(&row.line))
            .collect();
        let body_row = projection
            .lines
            .iter()
            .find(|row| line_text(&row.line).contains("这是什么情况?"))
            .expect("user message text row");
        assert!(
            line_text(&body_row.line).contains("[Image #1] 这是什么情况?"),
            "placeholder keeps closing bracket: {:?}",
            line_text(&body_row.line)
        );
        let chip_spans: Vec<_> = body_row
            .line
            .spans
            .iter()
            .filter(|span| span.content.as_ref() == "[Image #1]")
            .collect();
        assert_eq!(chip_spans.len(), 2, "body + inline code: {chip_spans:?}");
        assert_eq!(chip_spans[0].style.fg, Some(theme::ACCENT));
        assert!(chip_spans[0].style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(
            chip_spans[1].style.fg,
            Some(theme::WARNING),
            "inline code keeps code styling"
        );

        let expected_path = crate::chat_images::absolute_path(&shown);
        let expected_label = format!("▣  [Image #1]  {} · 4×2", expected_path.display());
        let label_index = texts
            .iter()
            .position(|text| text.contains(&expected_label))
            .expect("structured image label row");
        assert!(
            texts[label_index - 1]
                .strip_prefix(RAIL)
                .is_some_and(|rest| rest.trim().is_empty()),
            "spacer row separates text and image block: {texts:?}"
        );
        assert!(
            projection.lines[label_index - 1].action.is_none(),
            "spacer row is not an image hitbox"
        );

        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let label_rect = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton { rect, action, .. }
                    if *action == crate::keymap::Action::OpenImageViewer(expected_path.clone())
                        && rect.width < 60 =>
                {
                    Some(*rect)
                }
                _ => None,
            })
            .expect("compact clickable label rect");
        assert!(
            label_rect.x > app.chat_history_rect.unwrap().x,
            "label hitbox excludes the left rail"
        );
    }

    #[test]
    fn test_rendered_image_places_tag_and_full_path_at_bottom() {
        let (mut app, project, _store) = activity_test_app();
        let nested = project.path().join("deep_nested_subdir").join("assets");
        std::fs::create_dir_all(&nested).unwrap();
        let shown = nested.join("long_screenshot_name_for_wrapping_check.png");
        let expected_path = crate::chat_images::absolute_path(&shown);
        image::RgbaImage::from_pixel(200, 80, image::Rgba([1, 2, 3, 255]))
            .save(&shown)
            .unwrap();
        let mut picker = ratatui_image::picker::Picker::from_fontsize((10, 20));
        picker.set_protocol_type(ratatui_image::picker::ProtocolType::Sixel);
        app.inline_images.set_picker(Some(picker));
        app.agents[0].messages_mut().push(message(
            AiRole::User,
            "look @deep_nested_subdir/assets/long_screenshot_name_for_wrapping_check.png",
            None,
        ));

        let projection = build_chat_projection(&app, 60, 40, ChatPlacement::Tab);
        let pixel_indices: Vec<usize> = projection
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row.image.as_ref().map(|_| i))
            .collect();
        assert!(!pixel_indices.is_empty(), "expected inline pixel rows");
        for (expected_row, &idx) in pixel_indices.iter().enumerate() {
            assert_eq!(
                projection.lines[idx].image.as_ref().unwrap().row as usize,
                expected_row
            );
        }
        let first_pixel = *pixel_indices.first().unwrap();
        let last_pixel = *pixel_indices.last().unwrap();
        let spacer_text = line_text(&projection.lines[first_pixel - 1].line);
        assert!(
            spacer_text
                .strip_prefix(RAIL)
                .is_some_and(|rest| rest.trim().is_empty()),
            "spacer sits above the rendered image pixels, not a label: {spacer_text:?}"
        );
        let label_rows: Vec<String> = projection
            .lines
            .iter()
            .skip(last_pixel + 1)
            .take_while(|row| {
                row.action
                    == Some(crate::keymap::Action::OpenImageViewer(
                        expected_path.clone(),
                    ))
                    && row.image.is_none()
            })
            .map(|row| {
                let text = line_text(&row.line);
                text.strip_prefix(RAIL)
                    .unwrap_or(&text)
                    .trim_end()
                    .to_owned()
            })
            .collect();
        assert!(
            !label_rows.is_empty(),
            "image tag and full path must render immediately below the pixel rows"
        );
        let joined = label_rows.concat();
        assert!(
            joined.contains(&format!(
                "▣  [Image #1]  {} · 200×80",
                expected_path.display()
            )),
            "expected full absolute path and dimensions without truncation, got: {joined:?}"
        );
    }

    #[test]
    fn test_draft_placeholders_get_hitboxes_on_every_row_they_touch() {
        let (mut app, project, _store) = activity_test_app();
        let path = project.path().join("draft.png");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255]))
            .save(&path)
            .unwrap();
        app.handle_action(crate::keymap::Action::AiPaste(path.display().to_string()))
            .unwrap();
        let text = format!("abcdefgh{}", app.agent().input.text());
        app.agent_mut().input.set_text(text);
        let area = Rect::new(10, 5, 12, 3);

        let hitboxes = attachment_hitboxes(&app, area, 0);
        let rects: Vec<Rect> = hitboxes.iter().map(|(rect, _)| *rect).collect();
        assert_eq!(
            rects,
            [Rect::new(18, 5, 4, 1), Rect::new(10, 6, 6, 1)],
            "`[Image #1]` wraps after four cells"
        );
        assert!(hitboxes.iter().all(|(_, target)| target == &path));
        assert_eq!(
            attachment_hitboxes(&app, area, 1)
                .into_iter()
                .map(|(rect, _)| rect)
                .collect::<Vec<_>>(),
            [Rect::new(10, 5, 6, 1)],
            "scrolled-off rows have no hitbox"
        );
    }

    #[test]
    fn a_folded_paste_is_one_chip_and_wraps_like_plain_text() {
        let (mut app, _project, _store) = activity_test_app();
        app.handle_action(crate::keymap::Action::AiPaste("1\n2\n3\n4\n5\n6".into()))
            .unwrap();
        let text = format!("abcdefgh{}", app.agent().input.text());
        app.agent_mut().input.set_text(text.clone());

        let chips = paste_chips(&app);
        assert_eq!(chips.len(), 1, "one live label, one chip");
        let (styled, _) = input_rows_with(&text, 0, 12, &chips);
        let plain = input_rows(&text, 0, 12).0;
        assert_eq!(styled.len(), plain.len(), "styling never changes the wrap");
        for (styled, plain) in styled.iter().zip(plain.iter()) {
            let styled_text: String = styled
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert_eq!(styled_text, plain.spans[0].content);
        }
        assert!(
            styled
                .iter()
                .flat_map(|line| &line.spans)
                .any(|span| span.style.fg == Some(theme::ACCENT)),
            "the label is painted as a chip"
        );
    }

    #[test]
    fn a_folded_paste_registers_hitboxes_on_every_row_it_touches() {
        let (mut app, _project, _store) = activity_test_app();
        app.handle_action(crate::keymap::Action::AiPaste("1\n2\n3\n4\n5\n6".into()))
            .unwrap();
        let text = format!("abcdefgh{}", app.agent().input.text());
        app.agent_mut().input.set_text(text);
        let area = Rect::new(10, 5, 12, 3);

        let hitboxes = paste_hitboxes(&app, area, 0);
        assert_eq!(hitboxes.len(), 3, "the label wraps over three rows");
        assert!(hitboxes.iter().all(|(_, number)| *number == 1));
        assert!(
            hitboxes
                .iter()
                .all(|(rect, _)| area.contains((rect.x, rect.y).into())),
            "every rectangle stays inside the composer"
        );
        assert_eq!(
            paste_hitboxes(&app, area, 1)
                .into_iter()
                .map(|(rect, _)| rect)
                .collect::<Vec<_>>(),
            [
                Rect {
                    y: hitboxes[1].0.y - 1,
                    ..hitboxes[1].0
                },
                Rect {
                    y: hitboxes[2].0.y - 1,
                    ..hitboxes[2].0
                },
            ],
            "a scrolled-off row has no hitbox and remaining rows shift up by scroll"
        );
    }

    #[test]
    fn input_rows_with_chips_expands_tabs_and_skips_control_chars_like_layout() {
        let text = "a\t\u{0007}[Pasted text #1]";
        let chip_start = "a\t\u{0007}".chars().count();
        let chip_end = text.chars().count();
        let (plain_lines, plain_pos) = input_rows(text, chip_end, 40);
        let (chip_lines, chip_pos) = input_rows_with(
            text,
            chip_end,
            40,
            &[(chip_start..chip_end, Style::default().fg(theme::ACCENT))],
        );
        assert_eq!(plain_pos, chip_pos);
        let plain_rendered: Vec<String> = plain_lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();
        let chip_rendered: Vec<String> = chip_lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();
        assert_eq!(chip_rendered, plain_rendered);
        assert_eq!(chip_rendered, vec!["a   [Pasted text #1]"]);
    }

    #[test]
    fn completed_turns_fold_independently_and_keep_failed_call_counts() {
        let (mut app, _project, _store) = activity_test_app();
        let mut tool = message(AiRole::Assistant, "hidden_tool_title", Some("acp_activity"));
        tool.reasoning_content = Some("failed".into());
        tool.activity = Some(teshi_agent::backend::ToolActivityInfo {
            kind: Some("read".into()),
            input: Some(serde_json::json!({"path":"src/hidden.rs"})),
            locations: vec![],
        });
        app.agents[0].messages_mut().extend([
            message(AiRole::User, "First question", None),
            tool.clone(),
            message(AiRole::Assistant, "First answer", None),
            message(AiRole::User, "Second question", None),
            tool,
            message(AiRole::Assistant, "Second answer", None),
        ]);
        let folded = row_texts(&build_chat_lines(&app, 64, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            folded.contains("First answer") && folded.contains("Second answer"),
            "{folded}"
        );
        assert_eq!(folded.matches("1 failed").count(), 2, "{folded}");
        assert!(!folded.contains("src/hidden.rs"));
        app.ai_input_focused = true;
        app.agents[0].input.set_text("/fold".into());
        app.handle_action(crate::keymap::Action::AiSendMessage)
            .unwrap();
        assert_eq!(app.agents[0].chat.turns, [(3, true)].into_iter().collect());
        assert!(
            app.ai_input_focused,
            "opening process must keep the composer's focus"
        );
        let opened = row_texts(&build_chat_lines(&app, 64, 40, ChatPlacement::Tab)).join("\n");
        assert_eq!(opened.matches("Read src/hidden.rs").count(), 1, "{opened}");
        assert!(opened.contains("First answer") && opened.contains("Second answer"));
        for width in [22, 36, 64] {
            let label = fit_activity_header(
                "▸ ",
                "12 tool calls: 8 reads · 4 commands · 2 failed",
                width,
            );
            assert!(label.contains("2 failed"), "{label}");
            assert!(label.width() <= width);
        }
    }

    #[test]
    fn a_final_answer_with_embedded_reasoning_remains_visible_when_folded() {
        let (mut app, _project, _store) = activity_test_app();
        let mut answer = message(AiRole::Assistant, "FINAL_ANSWER", None);
        answer.reasoning_content = Some("FIRST_THOUGHT\nSECOND_THOUGHT".into());
        app.agents[0]
            .messages_mut()
            .extend([message(AiRole::User, "Question", None), answer]);
        let folded = row_texts(&build_chat_lines(&app, 60, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            folded.contains("FINAL_ANSWER") && !folded.contains("FIRST_THOUGHT"),
            "{folded}"
        );
        app.handle_action(crate::keymap::Action::AiToggleTurn(0))
            .unwrap();
        app.handle_action(crate::keymap::Action::AiToggleThought(1))
            .unwrap();
        let opened = row_texts(&build_chat_lines(&app, 60, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            opened.contains("SECOND_THOUGHT") && opened.contains("FINAL_ANSWER"),
            "{opened}"
        );
    }

    #[test]
    fn live_reasoning_takes_one_row_and_wait_chrome_is_not_copyable_content() {
        let (mut app, _project, _store) = activity_test_app();
        for width in [18, 32, 80] {
            let mut rows = Vec::new();
            push_thinking_state(
                &mut rows,
                "中文推理\nA second line with more detail",
                width,
                false,
                Some(StreamProgress {
                    tokens: 128,
                    speed: Some(45),
                }),
            );
            assert_eq!(rows.len(), 1, "{width}: {rows:?}");
            assert!(rows[0].width() <= width);
        }
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0].chat.last_activity =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        let projection = build_chat_projection(&app, 80, 30, ChatPlacement::Tab);
        assert!(
            projection
                .lines
                .iter()
                .any(|row| line_text(&row.line).contains("Waiting for agent"))
        );
        assert!(
            projection
                .blocks
                .iter()
                .all(|block| !block.text.contains("Waiting for agent"))
        );
        app.agents[0]
            .partial_response_mut()
            .push_str("REPLY_STREAM");
        let rows = row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            rows.contains("REPLY_STREAM") && !rows.contains("Waiting for agent"),
            "{rows}"
        );
    }

    #[test]
    fn interrupted_and_error_processes_fold_by_default_until_expanded() {
        let (mut app, _project, _store) = activity_test_app();
        *app.agents[0].messages_mut() = vec![
            message(AiRole::User, "Question", None),
            message(AiRole::Assistant, "PROGRESS_DETAIL", Some("agent_progress")),
            message(AiRole::Assistant, "incomplete", Some("agent_progress")),
        ];

        for state in [
            AiStatus::Idle,
            AiStatus::Error,
            AiStatus::Waiting,
            AiStatus::AwaitingApproval,
        ] {
            app.agents[0].chat.turns.clear();
            app.agents[0].chat.revision += 1;
            app.agents[0].status = state;
            let folded = row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
            assert!(
                !folded.contains("PROGRESS_DETAIL"),
                "{state:?} should hide process by default: {folded}"
            );
            assert!(folded.contains("▸ "), "{state:?}: {folded}");

            app.handle_action(crate::keymap::Action::AiToggleTurn(0))
                .unwrap();
            let expanded =
                row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
            assert!(
                expanded.contains("PROGRESS_DETAIL") && expanded.contains("incomplete"),
                "{state:?} expanded should show process: {expanded}"
            );
        }
    }

    #[test]
    fn crash_restored_cancelled_and_refusal_turns_fold_process_and_support_slash_fold() {
        let (mut app, project, _store) = activity_test_app();

        let mut thought = message(AiRole::Assistant, "", Some("acp_reasoning"));
        thought.reasoning_content = Some("HIDDEN_THOUGHT".into());
        let mut tool = message(AiRole::Assistant, "Read Cargo.toml", Some("acp_activity"));
        tool.reasoning_content = Some("completed".into());
        tool.activity = Some(teshi_agent::backend::ToolActivityInfo {
            kind: Some("read".into()),
            input: Some(serde_json::json!({"path": "Cargo.toml"})),
            locations: vec![],
        });
        let progress = message(
            AiRole::Assistant,
            "INTERMEDIATE_PROGRESS",
            Some("agent_progress"),
        );

        // 1. Crash & checkpoint restore (Idle, no final answer).
        let mut saved = crate::session::Session::from_messages(
            vec![
                message(AiRole::User, "First question", None),
                thought.clone(),
                tool.clone(),
                progress.clone(),
            ],
            None,
        );
        saved.backend_kind = Some(teshi_agent::backend::AgentBackendKind::Acp);
        app.agents[0] = crate::app::AgentThread::from_saved_session(0, saved, None, project.path());
        app.agents[0].chat.revision += 1;

        let restored = row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            restored.contains("▸ 1 tool call: 1 read"),
            "restored interrupted turn must fold with summary: {restored}"
        );
        assert!(
            !restored.contains("HIDDEN_THOUGHT") && !restored.contains("INTERMEDIATE_PROGRESS"),
            "restored interrupted turn must hide details by default: {restored}"
        );

        // /fold expands and collapses the restored turn.
        app.agents[0].input.set_text("/fold".into());
        app.handle_action(crate::keymap::Action::AiSendMessage)
            .unwrap();
        let expanded = row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            expanded.contains("▾ 1 tool call: 1 read")
                && expanded.contains("HIDDEN_THOUGHT")
                && expanded.contains("INTERMEDIATE_PROGRESS"),
            "expanded restored turn should reveal process: {expanded}"
        );
        app.agents[0].input.set_text("/fold".into());
        app.handle_action(crate::keymap::Action::AiSendMessage)
            .unwrap();
        let refolded = row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            refolded.contains("▸ 1 tool call: 1 read")
                && !refolded.contains("INTERMEDIATE_PROGRESS"),
            "re-folded restored turn should hide process again: {refolded}"
        );

        // 2. Cancelled & refusal turns also keep process folded while preserving Continue.
        for reason in ["cancelled", "refusal"] {
            app.agents[0].chat.turns.clear();
            app.agents[0].chat.revision += 1;
            app.agents[0].status = AiStatus::Idle;
            app.agents[0].last_finish_reason = Some(reason.into());
            let folded = row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
            assert!(
                folded.contains("▸ 1 tool call: 1 read")
                    && !folded.contains("INTERMEDIATE_PROGRESS"),
                "{reason} turn must stay folded by default: {folded}"
            );
            if reason == "cancelled" {
                assert!(folded.contains("Continue"), "{folded}");
            }
        }

        // 3. Subsequent normal turn leaves the earlier interrupted turn folded independently.
        app.agents[0].last_finish_reason = None;
        app.agents[0].messages_mut().extend([
            message(AiRole::User, "Follow-up", None),
            message(AiRole::Assistant, "Simple answer", None),
        ]);
        let multi = row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            multi.contains("▸ 1 tool call: 1 read")
                && multi.contains("Simple answer")
                && !multi.contains("INTERMEDIATE_PROGRESS"),
            "earlier interrupted turn must stay folded and simple answer must not fold: {multi}"
        );
        // One-step turn without process has no fold header.
        assert_eq!(multi.matches("▸ ").count(), 1, "{multi}");

        // /fold on a one-step reply without process reports no foldable process.
        app.agents[0].input.set_text("/fold".into());
        app.handle_action(crate::keymap::Action::AiSendMessage)
            .unwrap();
        assert_eq!(
            app.status,
            crate::i18n::t("status.no_foldable_chat_process")
        );
    }

    #[test]
    fn native_tool_loop_error_partial_tails_details_toggle_and_zh_locale_fold_cleanly() {
        let (mut app, _project, _store) = activity_test_app();

        // 1. Native tool_calls + Tool result interrupted mid-turn + leftover partial tails.
        app.agents[0].messages_mut().extend([
            message(AiRole::User, "Read README", None),
            AiChatMessage {
                role: AiRole::Assistant,
                content: "Checking file".into(),
                tool_calls: Some(vec![ToolCall {
                    id: "call_1".into(),
                    name: "read_file".into(),
                    arguments: r#"{"path":"README.md"}"#.into(),
                    execution_duration_ms: None,
                }]),
                tool_call_id: None,
                reasoning_content: None,
                source: Some("agent_progress".into()),
                activity: None,
                timestamp_ms: None,
            },
            AiChatMessage {
                role: AiRole::Tool,
                content: "TOOL_RESULT_BODY".into(),
                tool_calls: None,
                tool_call_id: Some("call_1".into()),
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: None,
            },
        ]);
        app.agents[0].status = AiStatus::Error;
        *app.agents[0].partial_response_mut() = "LEFTOVER_PARTIAL_REPLY".into();
        app.agents[0].mirrored_partial_reasoning = "LEFTOVER_PARTIAL_REASONING".into();

        let folded = row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            folded.contains("▸ 1 tool call: 1 read"),
            "native interrupted turn must fold with tool summary: {folded}"
        );
        assert!(
            !folded.contains("Checking file")
                && !folded.contains("TOOL_RESULT_BODY")
                && !folded.contains("LEFTOVER_PARTIAL_REPLY")
                && !folded.contains("LEFTOVER_PARTIAL_REASONING"),
            "folded error turn must hide native tool details and leftover partial tails: {folded}"
        );

        // Expanding via /fold reveals both tool output and any leftover partial tails.
        app.agents[0].input.set_text("/fold".into());
        app.handle_action(crate::keymap::Action::AiSendMessage)
            .unwrap();
        let expanded = row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            expanded.contains("▾ 1 tool call: 1 read")
                && expanded.contains("TOOL_RESULT_BODY")
                && expanded.contains("LEFTOVER_PARTIAL_REPLY"),
            "expanded error turn must reveal tool output and partial reply: {expanded}"
        );

        // 2. Global /details flag expands interrupted turns by default while AiToggleTurn can still close them.
        app.agents[0].chat.turns.clear();
        app.agents[0].activity_details_expanded = true;
        app.agents[0].chat.revision += 1;
        let details_open =
            row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            details_open.contains("▾ 1 tool call: 1 read")
                && details_open.contains("TOOL_RESULT_BODY"),
            "activity_details_expanded should default interrupted turns open: {details_open}"
        );
        app.handle_action(crate::keymap::Action::AiToggleTurn(0))
            .unwrap();
        let details_closed =
            row_texts(&build_chat_lines(&app, 80, 40, ChatPlacement::Tab)).join("\n");
        assert!(
            details_closed.contains("▸ 1 tool call: 1 read")
                && !details_closed.contains("TOOL_RESULT_BODY"),
            "AiToggleTurn should still collapse an interrupted turn when details are expanded: {details_closed}"
        );

        // 3. ZhCn locale localizes "Activity" on non-live interrupted turns without tool calls.
        struct ResetLocale;
        impl Drop for ResetLocale {
            fn drop(&mut self) {
                crate::i18n::set_effective_locale(teshi_engine::EffectiveUiLocale::En);
            }
        }
        let _reset_locale = ResetLocale;
        crate::i18n::set_effective_locale(teshi_engine::EffectiveUiLocale::ZhCn);
        app.agents[0].activity_details_expanded = false;
        app.agents[0].chat.turns.clear();
        app.agents[0].chat.revision += 1;
        *app.agents[0].partial_response_mut() = String::new();
        app.agents[0].mirrored_partial_reasoning.clear();
        *app.agents[0].messages_mut() = vec![
            message(AiRole::User, "问题", None),
            message(AiRole::Assistant, "中间过程", Some("agent_progress")),
        ];
        app.agents[0].status = AiStatus::Idle;
        let zh_folded = row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            zh_folded.contains("▸ 活动") && !zh_folded.contains("中间过程"),
            "ZhCn non-live interrupted turn should localize Activity header: {zh_folded}"
        );
    }

    #[test]
    fn live_turn_folds_thinking_tools_and_provisional_reply_with_speed_and_i18n() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "Inspect project", None));
        app.agents[0].status = AiStatus::Waiting;

        // 1. Live thinking shows token count and speed instead of scrolling text.
        let now = std::time::Instant::now();
        app.agents[0].chat.reasoning_rate.record(
            "a".repeat(200).as_str(),
            now - std::time::Duration::from_secs(2),
        );
        app.agents[0]
            .chat
            .reasoning_rate
            .record("b".repeat(200).as_str(), now);
        let (tx, rx) = std::sync::mpsc::channel();
        app.agents[0]
            .backend
            .attach_model_event_receiver_for_tests(rx);
        app.agents[0].backend.start().unwrap();
        tx.send(teshi_engine::llm::LlmEvent::ReasoningChunk {
            content: "HIDDEN_THINKING_BODY".into(),
        })
        .unwrap();
        app.poll_llm_events();

        let thinking_rows =
            row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            thinking_rows.contains("▸ Thinking (") && thinking_rows.contains("tok/s)"),
            "{thinking_rows}"
        );
        assert!(
            !thinking_rows.contains("HIDDEN_THINKING_BODY"),
            "{thinking_rows}"
        );

        // 2. Running tool replaces thinking on the single live row.
        let mut tool = message(AiRole::Assistant, "Read src/main.rs", Some("acp_activity"));
        tool.reasoning_content = Some("in_progress".into());
        app.agents[0].messages_mut().push(tool);
        app.agents[0].backend.take_partial_reasoning();
        let tool_rows = row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            tool_rows.contains("Read src/main.rs") && tool_rows.contains("▸ "),
            "{tool_rows}"
        );

        // 3. Provisional reply stays folded behind Replying… with token + speed.
        app.agents[0].messages_mut()[1].reasoning_content = Some("completed".into());
        app.agents[0].chat.clear_rates();
        app.agents[0].chat.reply_rate.record(
            "x".repeat(240).as_str(),
            now - std::time::Duration::from_secs(2),
        );
        app.agents[0]
            .chat
            .reply_rate
            .record("y".repeat(240).as_str(), now);
        *app.agents[0].partial_response_mut() = "PROVISIONAL_STREAM_TEXT".into();

        let replying_rows =
            row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            replying_rows.contains("▸ Replying… (") && replying_rows.contains("tok/s)"),
            "{replying_rows}"
        );
        assert!(
            !replying_rows.contains("PROVISIONAL_STREAM_TEXT"),
            "{replying_rows}"
        );

        // 4. Selecting /fold from the composer reveals tools and streaming reply.
        for ch in "/fold".chars() {
            app.handle_action(crate::keymap::Action::AiSendChar(ch))
                .unwrap();
        }
        assert!(app.slash_suggestion_active);
        assert!(
            app.matching_slash_commands("fold")
                .iter()
                .any(|command| command.name == "fold"),
            "/fold should appear in slash command suggestions while streaming"
        );
        app.handle_action(crate::keymap::Action::AiSlashSelect)
            .unwrap();
        let expanded_rows =
            row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            expanded_rows.contains("▾ ")
                && expanded_rows.contains("Read src/main.rs")
                && expanded_rows.contains("PROVISIONAL_STREAM_TEXT"),
            "{expanded_rows}"
        );

        // 5. Submitting /fold directly closes the same turn without queuing a prompt.
        app.agents[0].input.set_text("/fold".into());
        app.handle_action(crate::keymap::Action::AiSendMessage)
            .unwrap();
        assert_eq!(app.agents[0].status, AiStatus::Waiting);
        assert_eq!(app.agents[0].messages().len(), 2);
        assert!(app.agents[0].chat.queue.is_empty());
        let refolded_rows =
            row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            refolded_rows.contains("▸ Replying…")
                && !refolded_rows.contains("PROVISIONAL_STREAM_TEXT"),
            "{refolded_rows}"
        );

        // Permission prompts remain visible when the turn is folded.
        app.agents[0].pending_acp_permission = Some(crate::app::AcpPermissionPrompt {
            summary: String::new(),
            request_id: 1,
            options: vec![teshi_agent::backend::PermissionChoice {
                id: "allow".into(),
                label: Some("Allow once".into()),
                kind: Some("allow_once".into()),
            }],
            selected: 0,
        });
        app.agents[0].status = AiStatus::AwaitingApproval;
        let approval_rows =
            row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            !approval_rows.contains("PROVISIONAL_STREAM_TEXT")
                && approval_rows.contains("Allow once"),
            "{approval_rows}"
        );
    }

    #[test]
    fn native_reasoning_transitions_to_replying_without_clearing_partial_reasoning() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "Explain the diff", None));
        app.agents[0].status = AiStatus::Waiting;

        let (tx, rx) = std::sync::mpsc::channel();
        app.agents[0]
            .backend
            .attach_model_event_receiver_for_tests(rx);
        app.agents[0].backend.start().unwrap();
        tx.send(teshi_engine::llm::LlmEvent::ReasoningChunk {
            content: "Inspecting the modified files".into(),
        })
        .unwrap();
        app.poll_llm_events();

        let thinking_rows =
            row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            thinking_rows.contains("▸ Thinking ("),
            "Should show Thinking while reasoning streams: {thinking_rows}"
        );

        // Native runtime keeps partial_reasoning until Done; once reply chunks
        // arrive, the folded live row must switch to Replying… and the expanded
        // view must render the finished reasoning as Thought.
        tx.send(teshi_engine::llm::LlmEvent::Chunk {
            content: "Here is the summary of changes.".into(),
        })
        .unwrap();
        app.poll_llm_events();
        assert!(!app.agents[0].backend.partial_reasoning().is_empty());

        let replying_rows =
            row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            replying_rows.contains("▸ Replying… ("),
            "Folded live row must switch to Replying…: {replying_rows}"
        );
        assert!(
            !replying_rows.contains("▸ Thinking"),
            "Must not stay stuck on Thinking once reply streams: {replying_rows}"
        );

        app.handle_action(crate::keymap::Action::AiToggleTurn(0))
            .unwrap();
        let expanded_rows =
            row_texts(&build_chat_lines(&app, 80, 30, ChatPlacement::Tab)).join("\n");
        assert!(
            expanded_rows.contains("▸ Thought: Inspecting the modified files")
                && expanded_rows.contains("Here is the summary of changes."),
            "Expanded view should show completed Thought + streaming reply: {expanded_rows}"
        );
    }

    #[test]
    fn activity_layout_reuses_completed_groups_and_tracks_updates() {
        let (mut app, _project, _store) = activity_test_app();
        for index in 0..1000 {
            app.agents[0].messages_mut().push(AiChatMessage {
                role: AiRole::Assistant,
                content: format!("Read file {index}: 中文 tool title"),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: Some("completed".into()),
                source: Some("acp_activity".into()),
                activity: None,
                timestamp_ms: None,
            });
        }
        let started = std::time::Instant::now();
        let first = build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        let cold = started.elapsed();
        let started = std::time::Instant::now();
        let second = build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        eprintln!("1000 tools: cold={cold:?}, warm={:?}", started.elapsed());
        assert!(std::rc::Rc::ptr_eq(&first.lines[0], &second.lines[0]));
        app.agents[0].messages_mut()[500].reasoning_content = Some("failed".into());
        let changed = build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        assert!(!std::rc::Rc::ptr_eq(&second.lines[0], &changed.lines[0]));
        assert!(
            changed
                .lines
                .iter()
                .any(|line| line_text(&line.line).contains("1 failed"))
        );
        app.agents[0].messages_mut().clear();
        build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        assert!(app.chat_layout_cache.borrow().activities.is_empty());
    }

    #[test]
    fn history_layout_reuses_rows_and_invalidates_content_and_width() {
        let (mut app, _project, _store) = activity_test_app();
        for index in 0..1000 {
            app.agents[0].messages_mut().push(AiChatMessage {
                role: AiRole::Assistant,
                content: format!("Message {index}: **中文** repeated text\n").repeat(8),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: None,
            });
        }
        let started = std::time::Instant::now();
        let first = build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        let cold = started.elapsed();
        let started = std::time::Instant::now();
        let second = build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        eprintln!("1000 messages: cold={cold:?}, warm={:?}", started.elapsed());
        assert_eq!(first.lines.len(), second.lines.len());
        assert!(std::rc::Rc::ptr_eq(&first.lines[0], &second.lines[0]));
        app.agents[0].messages_mut()[0].content = "Changed".into();
        let changed = build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        assert!(!std::rc::Rc::ptr_eq(&second.lines[0], &changed.lines[0]));
        let resized = build_chat_projection(&app, 40, 24, ChatPlacement::Tab);
        assert!(!std::rc::Rc::ptr_eq(&changed.lines[0], &resized.lines[0]));
        app.agents[0].messages_mut().clear();
        build_chat_projection(&app, 40, 24, ChatPlacement::Tab);
        assert!(app.chat_layout_cache.borrow().entries.is_empty());
    }

    #[test]
    fn chat_projection_reuses_full_cache_when_composer_height_changes() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "Hello", None));
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::Assistant, "World", None));
        let tall = build_chat_projection(&app, 80, 30, ChatPlacement::Tab);
        let shorter = build_chat_projection(&app, 80, 26, ChatPlacement::Tab);
        assert!(
            std::rc::Rc::ptr_eq(&tall, &shorter),
            "changing chat viewport height when composer wraps should reuse cached projection"
        );
    }

    #[test]
    fn chat_projection_caches_resolved_tool_calls() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::Assistant,
            content: "Checking files".into(),
            tool_calls: Some(vec![ToolCall {
                id: "call_1".into(),
                name: "read_file".into(),
                arguments: r#"{"path":"README.md"}"#.into(),
                execution_duration_ms: Some(12),
            }]),
            tool_call_id: None,
            reasoning_content: None,
            source: Some("agent_progress".into()),
            activity: None,
            timestamp_ms: None,
        });
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::Tool,
            content: "ok".into(),
            tool_calls: None,
            tool_call_id: Some("call_1".into()),
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: None,
        });
        let first = build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        assert!(
            app.chat_layout_cache.borrow().entries.contains_key(&0),
            "resolved tool-call message should be cached"
        );
        // Append a later user message to miss cache.full and verify entry 0 is reused.
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::User, "Next turn", None));
        let second = build_chat_projection(&app, 80, 24, ChatPlacement::Tab);
        assert!(std::rc::Rc::ptr_eq(&first.lines[0], &second.lines[0]));
    }

    #[test]
    fn progress_header_is_muted_and_final_header_is_green() {
        let progress = role_header(AiRole::Assistant, Some("agent_progress"), false, None);
        assert_eq!(progress.spans.len(), 1);
        assert_eq!(progress.spans[0].style.fg, Some(theme::MUTED));
        let final_reply = role_header(AiRole::Assistant, None, false, None);
        assert_eq!(final_reply.spans[0].style.fg, Some(theme::SUCCESS));
        assert_eq!(
            final_reply.spans.len(),
            1,
            "unfinished replies carry no mark"
        );
    }

    #[test]
    fn every_finished_answer_keeps_its_green_rail() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().extend([
            message(AiRole::User, "QUESTION_ONE", None),
            message(AiRole::Assistant, "ANSWER_ONE", None),
            message(AiRole::User, "QUESTION_TWO", None),
            message(AiRole::Assistant, "ANSWER_TWO", None),
        ]);
        // The cue sits on the reply's header, so the marked row is the one that opens the
        // answer; the row under it is what the user reads.
        let marks = |app: &App| {
            let projection = build_chat_projection(app, 80, 40, ChatPlacement::Tab);
            let rows: Vec<String> = projection
                .lines
                .iter()
                .map(|row| line_text(&row.line))
                .collect();
            rows.iter()
                .enumerate()
                .filter_map(|(index, text)| {
                    if !text.contains('✓') {
                        return None;
                    }
                    let mark = projection.lines[index]
                        .line
                        .spans
                        .iter()
                        .find(|span| span.content.contains('✓'))
                        .unwrap();
                    assert_eq!(mark.style.fg, Some(theme::SUCCESS), "completion mark");
                    let rail = &projection.lines[index].line.spans[0];
                    assert_eq!(rail.content, RAIL, "finished answers keep the green bar");
                    assert_eq!(rail.style.fg, Some(theme::SUCCESS), "green bar colour");
                    rows[index + 1..]
                        .iter()
                        .find(|row| !row.is_empty())
                        .cloned()
                })
                .collect::<Vec<_>>()
        };
        app.agents[0].completed_answers = [1, 3].into_iter().collect();
        let marked = marks(&app);
        assert_eq!(
            marked.len(),
            2,
            "each finished answer is marked: {marked:?}"
        );
        assert!(marked[0].contains("ANSWER_ONE"), "{marked:?}");
        assert!(marked[1].contains("ANSWER_TWO"), "{marked:?}");

        app.agents[0].status = AiStatus::Waiting;
        let running = marks(&app);
        assert_eq!(
            running.len(),
            2,
            "finished answers keep their cues during the next turn: {running:?}"
        );

        app.agents[0].messages_mut().extend([
            message(AiRole::User, "QUESTION_THREE", None),
            message(AiRole::Assistant, "ANSWER_THREE", None),
        ]);
        app.agents[0].completed_answers.insert(5);
        app.agents[0].status = AiStatus::Idle;
        let newest = marks(&app);
        assert_eq!(newest.len(), 3, "{newest:?}");
        assert!(newest[2].contains("ANSWER_THREE"), "{newest:?}");

        app.agents[0].messages_mut().extend([
            message(AiRole::User, "QUESTION_FOUR", None),
            message(AiRole::Assistant, "CANCELLED_ANSWER", None),
        ]);
        app.agents[0].last_finish_reason = Some("cancelled".into());
        let cancelled = marks(&app);
        assert_eq!(cancelled.len(), 3, "{cancelled:?}");
        assert!(
            !cancelled.iter().any(|row| row.contains("CANCELLED_ANSWER")),
            "a cancelled turn earns no marker: {cancelled:?}"
        );
    }

    use super::*;

    fn buffer_row_text(buf: &ratatui::buffer::Buffer, y: u16) -> String {
        let mut out = String::new();
        let mut x = buf.area.x;
        while x < buf.area.right() {
            let sym = buf[(x, y)].symbol();
            out.push_str(sym);
            x = x.saturating_add(sym.width().max(1) as u16);
        }
        out
    }

    #[test]
    fn chat_panel_title_follows_the_ui_locale() {
        let _guard = crate::i18n::effective_locale();
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].title = "Login Flow".into();
        let area = Rect::new(0, 0, 120, 12);

        crate::i18n::set_effective_locale(teshi_engine::EffectiveUiLocale::ZhCn);
        let mut zh_term =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(area.width, area.height))
                .unwrap();
        zh_term
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
            .unwrap();
        let zh_top = buffer_row_text(zh_term.backend().buffer(), 0);
        assert!(
            !zh_top.contains("AI 对话"),
            "AI 对话 prefix removed: {zh_top}"
        );
        assert!(zh_top.contains("会话"), "left Chats chip in zh: {zh_top}");
        assert!(
            zh_top.contains("Login Flow"),
            "conversation title shown: {zh_top}"
        );
        assert!(
            zh_top.contains("审批: 手动 ▾"),
            "right approval badge in zh: {zh_top}"
        );
        assert!(
            zh_top.find("会话").unwrap() < zh_top.find("Login Flow").unwrap()
                && zh_top.find("Login Flow").unwrap() < zh_top.find("审批: 手动 ▾").unwrap(),
            "order must be Chats (left) -> title -> Approval (right): {zh_top}"
        );

        crate::i18n::set_effective_locale(teshi_engine::EffectiveUiLocale::En);
        let mut en_term =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(area.width, area.height))
                .unwrap();
        en_term
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
            .unwrap();
        let en_top = buffer_row_text(en_term.backend().buffer(), 0);
        assert!(
            !en_top.contains("AI Chat"),
            "AI Chat prefix removed: {en_top}"
        );
        assert!(en_top.contains("Chats"), "left Chats chip in en: {en_top}");
        assert!(
            en_top.contains("Approval: Manual ▾"),
            "right approval badge in en: {en_top}"
        );
        assert!(
            en_top.find("Chats").unwrap() < en_top.find("Login Flow").unwrap()
                && en_top.find("Login Flow").unwrap() < en_top.find("Approval: Manual ▾").unwrap(),
            "order must be Chats (left) -> title -> Approval (right): {en_top}"
        );
        crate::i18n::set_effective_locale(_guard);
    }

    #[test]
    fn top_right_approval_badge_renders_for_acp_and_native_with_semantic_tiers_and_click() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};
        use teshi_agent::approval::ApprovalMode;
        use teshi_agent::backend::AgentBackendKind;
        use teshi_agent_runtime::backend::AgentBackendRuntime;

        let previous = crate::i18n::effective_locale();
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agents[0].title = "ACP Debug".into();
        app.agents[0].backend = AgentBackendRuntime::new(AgentBackendKind::Acp, 1);

        // 1. ACP mode still displays Teshi's own approval badge in the top-right corner.
        crate::i18n::set_effective_locale(teshi_engine::EffectiveUiLocale::ZhCn);
        for (mode, expected_label, expected_bg) in [
            (ApprovalMode::Manual, "审批: 手动 ▾", theme::CHAT_CHIP_BG),
            (ApprovalMode::Auto, "审批: 自动 ▾", theme::WARNING),
            (ApprovalMode::Bypass, "审批: 免审批 ▾", theme::ERROR),
        ] {
            app.clickable_regions.clear();
            app.agents[0].acp_approval = Some(mode);
            let mut terminal = Terminal::new(TestBackend::new(90, 16)).unwrap();
            terminal
                .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
                .unwrap();
            let buf = terminal.backend().buffer();
            let top_row = buffer_row_text(buf, 0);
            assert!(
                top_row.contains(expected_label),
                "ACP top border must show {expected_label}: {top_row}"
            );
            let badge_hit = app
                .clickable_regions
                .iter()
                .find_map(|region| match region {
                    ClickableRegion::ApprovalBadge {
                        row_y,
                        col_x,
                        col_right,
                    } => Some((*row_y, *col_x, *col_right)),
                    _ => None,
                })
                .expect("ACP top border must register ApprovalBadge hitbox");
            assert_eq!(badge_hit.0, 0);
            assert_eq!(buf[(badge_hit.1, 0)].bg, expected_bg);

            // Top-left Chats chip must never collide with the top-right approval badge.
            let chats_hit = app
                .clickable_regions
                .iter()
                .find_map(|region| match region {
                    ClickableRegion::ActionButton {
                        rect,
                        action: crate::keymap::Action::AiToggleSidebar,
                        ..
                    } => Some(*rect),
                    _ => None,
                })
                .expect("Chats chip must register AiToggleSidebar hitbox");
            assert_eq!(chats_hit.x, 1, "Chats chip sits at top-left border");
            assert!(
                chats_hit.right() < badge_hit.1,
                "Chats chip and ApprovalBadge must not overlap"
            );
        }

        // 2. Clicking the top-right approval badge in ACP mode opens Teshi's approval picker.
        let (row_y, col_x, _) = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ApprovalBadge {
                    row_y,
                    col_x,
                    col_right,
                } => Some((*row_y, *col_x, *col_right)),
                _ => None,
            })
            .unwrap();
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            col_x + 1,
            row_y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(
            app.approval_panel_active,
            "clicking top-right approval badge must open Teshi's approval modal"
        );

        // 3. Narrow panels step down gracefully to compact labels without overlapping.
        app.approval_panel_active = false;
        app.agents[0].acp_approval = Some(ApprovalMode::Auto);
        for width in [50u16, 38u16] {
            let mut terminal = Terminal::new(TestBackend::new(width, 14)).unwrap();
            terminal
                .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
                .unwrap();
            let top_row = buffer_row_text(terminal.backend().buffer(), 0);
            assert!(
                top_row.contains("自动 ▾"),
                "narrow width {width} must keep compact approval badge: {top_row}"
            );
            assert!(
                !top_row.contains("审批: 自动"),
                "narrow width {width} should drop prefix to save space: {top_row}"
            );
        }

        // 4. Embedded placement (MindMap side panel) omits the Chats toggle while keeping
        //    the conversation title (or fallback when empty) and the top-right approval badge.
        app.agents[0].title = "Embedded Thread".into();
        let mut emb_term = Terminal::new(TestBackend::new(72, 14)).unwrap();
        emb_term
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Embedded))
            .unwrap();
        let emb_top = buffer_row_text(emb_term.backend().buffer(), 0);
        assert!(
            !emb_top.contains("会话"),
            "embedded omits Chats chip: {emb_top}"
        );
        assert!(emb_top.contains("Embedded Thread"), "{emb_top}");
        assert!(emb_top.contains("审批: 自动 ▾"), "{emb_top}");

        app.agents[0].title.clear();
        emb_term
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Embedded))
            .unwrap();
        let emb_empty_top = buffer_row_text(emb_term.backend().buffer(), 0);
        assert!(
            emb_empty_top.contains("AI 对话"),
            "empty embedded panel falls back to localized panel title: {emb_empty_top}"
        );

        // 5. Approval modal renders localized options with aligned labels and clickable descriptions.
        app.approval_panel_active = true;
        app.approval_panel_selection = 0;
        let mut modal_term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        modal_term.draw(|f| crate::ui::render(f, &mut app)).unwrap();
        let modal_rows: Vec<String> = (0..24)
            .map(|y| buffer_row_text(modal_term.backend().buffer(), y))
            .collect();
        let modal_text = modal_rows.join("\n");
        for expected in [
            "审批模式",
            "▶ 手动",
            "○ 自动",
            "  免审批",
            "修改入队并等待用户确认（Y/N）",
            "跳过全部审批——立即执行并应用修改",
        ] {
            assert!(
                modal_text.contains(expected),
                "approval modal missing `{expected}`:\n{modal_text}"
            );
        }
        // Clicking the description row of option 2 (Bypass) selects Bypass immediately.
        let bypass_desc_row = app
            .clickable_regions
            .iter()
            .filter_map(|region| match region {
                ClickableRegion::ApprovalOption {
                    option_idx: 2,
                    row_y,
                    col_x,
                    ..
                } => Some((*row_y, *col_x)),
                _ => None,
            })
            .nth(1)
            .expect("description row must also expose ApprovalOption hitbox");
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            bypass_desc_row.1 + 2,
            bypass_desc_row.0,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(!app.approval_panel_active);
        assert_eq!(app.effective_approval_mode(), ApprovalMode::Bypass);

        crate::i18n::set_effective_locale(previous);
    }

    fn activity_test_app() -> (App, tempfile::TempDir, tempfile::TempDir) {
        let project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();
        let feature = project.path().join("sample.feature");
        std::fs::write(&feature, "Feature: Sample\n").unwrap();
        let mut app = App::from_file(
            &feature,
            crate::config::load_config().unwrap(),
            store.path().to_path_buf(),
        )
        .unwrap();
        // Replace the whole agent list, not only index 0: a leaked session-dir
        // override can restore live conversations and leave `selected_agent`
        // pointing at one of them.
        app.persist_sidebar_state = false;
        app.agents = vec![crate::app::AgentThread::new_with_backend(
            0,
            "Native",
            teshi_agent::backend::AgentBackendKind::Native,
        )];
        app.selected_agent = 0;
        app.next_agent_id = 1;
        (app, project, store)
    }

    #[test]
    fn composer_omits_context_metrics_and_elapsed_runtime() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].task_elapsed = std::time::Duration::from_secs(125);
        app.agents[0].task_started = None;
        app.agents[0].last_input_tokens = None;
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        for focused in [true, false] {
            terminal
                .draw(|frame| {
                    render_chat_panel(frame, &mut app, frame.area(), focused, ChatPlacement::Tab)
                })
                .unwrap();
            let screen: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(
                !screen.contains("2m05s"),
                "composer must omit duplicate elapsed runtime: {screen}"
            );
            assert!(
                !screen.contains("ctx"),
                "composer must omit context metrics: {screen}"
            );
            assert!(!screen.contains("Enter send"), "{screen}");
        }
    }

    #[test]
    fn completed_marker_survives_the_next_running_turn() {
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::Assistant, "first answer", None));
        app.agents[0].completed_answers.insert(0);
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0]
            .partial_response_mut()
            .push_str("second answer in progress");
        let projection = build_chat_projection(&app, 80, 40, ChatPlacement::Tab);
        let rows: Vec<String> = projection
            .lines
            .iter()
            .map(|row| line_text(&row.line))
            .collect();
        assert!(
            rows.iter().any(|row| row.contains('✓')),
            "the previous answer keeps its completion cue: {rows:?}"
        );
    }

    #[test]
    fn finished_turn_leaves_no_stream_cursor() {
        let (mut idle, _project, _store) = activity_test_app();
        idle.active_tab = crate::app::MainTab::Ai;
        idle.agents[0]
            .partial_response_mut()
            .push_str("partial text");
        idle.agents[0].status = AiStatus::Idle;
        let idle_projection = build_chat_projection(&idle, 80, 40, ChatPlacement::Tab);
        assert!(
            idle_projection
                .lines
                .iter()
                .all(|row| !line_text(&row.line).contains(STREAM_CURSOR)),
            "a finished turn must not keep the streaming cursor"
        );

        let (mut running, _project, _store) = activity_test_app();
        running.active_tab = crate::app::MainTab::Ai;
        running.agents[0]
            .partial_response_mut()
            .push_str("partial text");
        running.agents[0].status = AiStatus::Waiting;
        let running_projection = build_chat_projection(&running, 80, 40, ChatPlacement::Tab);
        assert!(
            running_projection
                .lines
                .iter()
                .any(|row| line_text(&row.line).contains(STREAM_CURSOR)),
            "a running turn keeps the streaming cursor"
        );
    }

    #[test]
    fn sidebar_marks_draft_alongside_session_status_without_showing_its_contents() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        let draft_lines = ["first private line", "second private line"];
        app.agents[0].input.set_text(draft_lines.join("\n"));
        app.agents[0].last_activity_at =
            std::time::SystemTime::now() - std::time::Duration::from_secs(22 * 3600 + 60);
        app.agents.push(crate::app::AgentThread::new_with_backend(
            1,
            "Other conversation",
            teshi_agent::backend::AgentBackendKind::Native,
        ));
        app.selected_agent = 1;
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        let draw_card = |terminal: &mut Terminal<TestBackend>, app: &mut App| {
            terminal
                .draw(|frame| crate::ui::render(frame, app))
                .unwrap();
            let rect = app
                .clickable_regions
                .iter()
                .find_map(|region| match region {
                    ClickableRegion::ActionButton {
                        rect,
                        action: crate::keymap::Action::AgentSelect(0),
                        ..
                    } => Some(*rect),
                    _ => None,
                })
                .expect("draft conversation card");
            let buffer = terminal.backend().buffer();
            let rows = [rect.y, rect.y + 1].map(|y| {
                (rect.x..rect.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            });
            (rect, rows)
        };
        let draft_label = crate::i18n::t("chat.sidebar.draft");
        let assert_draft = |rows: &[String; 2]| {
            assert!(rows[0].contains(draft_label), "{rows:?}");
            assert!(!rows[1].contains(draft_label), "{rows:?}");
            for line in draft_lines {
                assert!(rows.iter().all(|row| !row.contains(line)), "{rows:?}");
            }
        };

        let (rect, rows) = draw_card(&mut terminal, &mut app);
        assert_draft(&rows);
        assert!(rows[0].trim_end().ends_with(draft_label), "{rows:?}");
        assert!(!rows[0].contains("22h"), "{rows:?}");
        let draft_x = rect.right() - 1 - draft_label.width() as u16;
        assert_eq!(
            terminal.backend().buffer()[(draft_x, rect.y)].fg,
            theme::DRAFT_YELLOW
        );
        for (status, completion, badge) in [
            (AiStatus::Waiting, false, "chat.sidebar.working"),
            (
                AiStatus::AwaitingApproval,
                false,
                "chat.sidebar.awaiting_approval",
            ),
            (AiStatus::Idle, true, "chat.sidebar.done"),
        ] {
            app.agents[0].status = status;
            app.agents[0].set_unseen_completion(completion);
            let (_, rows) = draw_card(&mut terminal, &mut app);
            assert!(rows[0].contains(crate::i18n::t(badge)), "{rows:?}");
            assert_draft(&rows);
            assert!(rows[0].trim_end().ends_with(draft_label), "{rows:?}");
        }

        let (rect, _) = draw_card(&mut terminal, &mut app);
        app.mouse_position = Some((rect.x + 1, rect.y));
        let (_, rows) = draw_card(&mut terminal, &mut app);
        assert!(rows[0].contains('✓'), "{rows:?}");
        assert_draft(&rows);

        app.agents[0].input.set_text(String::new());
        app.agents[0].set_unseen_completion(false);
        app.mouse_position = None;
        let (_, rows) = draw_card(&mut terminal, &mut app);
        assert!(
            rows.iter().all(|row| !row.contains(draft_label)),
            "{rows:?}"
        );
        assert!(rows[0].trim_end().ends_with("22h"), "{rows:?}");
    }

    #[test]
    fn the_chat_list_uses_two_line_cards_and_lifecycle_sections_without_completion_dots() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0].task_started =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(3));
        app.agents.push(crate::app::AgentThread::new_with_backend(
            1,
            "Second",
            teshi_agent::backend::AgentBackendKind::Native,
        ));
        app.agents[1].unseen_completion = true;
        app.agents[1].last_activity_at =
            std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        app.agents.push(crate::app::AgentThread::new_with_backend(
            2,
            "Third",
            teshi_agent::backend::AgentBackendKind::Acp,
        ));
        app.agents[2].selected_acp_id = Some("claude-code".into());
        app.installed_acp_agents
            .push(crate::acp_agents::InstalledAgent {
                id: "claude-code".into(),
                name: "Claude Code".into(),
                program: std::path::PathBuf::from("claude"),
                args: Vec::new(),
                env: Default::default(),
                env_from: Default::default(),
                ..Default::default()
            });
        app.agents[2].settled = true;

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();

        let rect_of = |app: &App, agent: usize| {
            app.clickable_regions
                .iter()
                .find_map(|region| match region {
                    ClickableRegion::ActionButton {
                        rect,
                        action: crate::keymap::Action::AgentSelect(index),
                        ..
                    } if *index == agent => Some(*rect),
                    _ => None,
                })
        };
        let buffer = terminal.backend().buffer();
        let row_text = |y: u16, rect: Rect| -> String {
            (rect.x..rect.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        };

        let active = rect_of(&app, 1).expect("active card");
        let working = rect_of(&app, 0).expect("working card");
        assert_eq!(active.height, 2);
        assert_eq!(working.height, 2);
        assert!(active.y < working.y);
        // Settled is collapsed by default: its card is hidden behind the `Settled 1 >` drawer.
        assert!(rect_of(&app, 2).is_none());

        let active_top = row_text(active.y, active);
        assert!(active_top.contains("Second"));
        assert!(
            active_top.contains("Done") || active_top.contains("已完成"),
            "unread finished conversation shows green completion text: {active_top}"
        );
        assert!(
            (active.x..active.right()).any(|x| buffer[(x, active.y)].fg == theme::SUCCESS),
            "unread completion text uses green accent: {active_top}"
        );
        assert!(!active_top.contains('●'));

        let working_top = row_text(working.y, working);
        assert!(working_top.contains("3s"));
        assert!(
            (working.x..working.right()).any(|x| buffer[(x, working.y)].fg == theme::WARNING),
            "working spinner and elapsed seconds use yellow accent: {working_top}"
        );

        let sidebar_text: String = (0..30)
            .map(|y| (0..42).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(sidebar_text.contains("Working"), "{sidebar_text}");
        assert!(sidebar_text.contains("Settled"), "{sidebar_text}");
        assert!(sidebar_text.contains("1 >"), "{sidebar_text}");
        assert!(!sidebar_text.contains('●'), "{sidebar_text}");
        assert!(!sidebar_text.contains('⑂'), "{sidebar_text}");

        // Settled header is pinned at the bottom right above the action strip (row 26 of 30).
        let settled_header_y = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiSidebarToggleSettled,
                    ..
                } => Some(rect.y),
                _ => None,
            })
            .expect("settled header exists");
        assert_eq!(settled_header_y, 26);

        // A hairline in the Active-divider style separates the Working shelf
        // from the Settled drawer.
        {
            let buffer = terminal.backend().buffer();
            let has_rule = (working.y + working.height..settled_header_y)
                .any(|y| (working.x..working.right()).all(|x| buffer[(x, y)].symbol() == "─"));
            assert!(
                has_rule,
                "expected a hairline between the Working shelf and the Settled drawer"
            );
        }

        // Selecting the card must not clear the completion mark (doc-5): the
        // green finished label survives selection.
        app.handle_action(crate::keymap::Action::AgentSelect(1))
            .unwrap();
        assert!(app.agents[1].unseen_completion);
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let active_after = rect_of(&app, 1).expect("active card after select");
        let active_after_top: String = (active_after.x..active_after.right())
            .map(|x| terminal.backend().buffer()[(x, active_after.y)].symbol())
            .collect();
        assert!(
            active_after_top.contains("Done") || active_after_top.contains("已完成"),
            "the completion label survives selection: {active_after_top}"
        );

        // Expanding the Settled drawer reveals the 2-line muted Settled card with ACP name.
        app.handle_action(crate::keymap::Action::AiSidebarToggleSettled)
            .unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let settled = rect_of(&app, 2).expect("expanded settled card");
        assert_eq!(settled.height, 2);
        let working_after = rect_of(&app, 0).expect("working card");
        assert!(working_after.y < settled.y);
        let settled_bottom: String = (settled.x..settled.right())
            .map(|x| terminal.backend().buffer()[(x, settled.y + 1)].symbol())
            .collect();
        assert!(settled_bottom.contains("Claude Code"), "{settled_bottom}");
    }

    #[test]
    fn working_shelf_caps_visible_cards_at_four_and_exposes_internal_scrollbar() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        // Raise the per-group card cap to 5 so one workspace group renders >4 cards
        // and exercises the Working shelf's 4-card viewport height cap and scrollbar.
        app.set_ai_sidebar_group_limit(5);
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0].task_started = Some(std::time::Instant::now());
        for i in 1..6 {
            let mut agent = crate::app::AgentThread::new_with_backend(
                i,
                &format!("Working {i}"),
                teshi_agent::backend::AgentBackendKind::Native,
            );
            agent.status = AiStatus::Waiting;
            agent.task_started = Some(std::time::Instant::now());
            app.agents.push(agent);
        }

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();

        let working_rect = app.ai_sidebar_working_rect.expect("working rect");
        assert_eq!(working_rect.height, 12);
        assert!(
            app.vertical_scrollbars
                .iter()
                .any(|(target, _)| *target == crate::app::VerticalScrollTarget::AiSidebarWorking),
            "exceeding 4 working cards registers an internal scrollbar"
        );
    }

    #[test]
    fn long_branch_names_are_middle_ellipsized_in_sidebar_cards() {
        let out = super::super::middle_ellipsize_to_cols("feat/tui-gui-chrome-mindmap-canvas", 26);
        assert!(out.contains('…'), "{out}");
        assert!(out.starts_with("feat/"), "{out}");
        assert!(out.ends_with("canvas"), "{out}");
    }

    #[test]
    fn clicking_either_row_of_two_line_card_selects_and_highlights_both_rows() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = false;
        let now = std::time::SystemTime::now();
        app.agents[0].last_activity_at = now - std::time::Duration::from_secs(60);
        app.agents.push(crate::app::AgentThread::new_with_backend(
            1,
            "Recent Thread",
            teshi_agent::backend::AgentBackendKind::Native,
        ));
        app.agents[1].last_activity_at = now;
        app.selected_agent = 1;

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();

        let rect_of = |app: &App, agent: usize| {
            app.clickable_regions
                .iter()
                .find_map(|region| match region {
                    ClickableRegion::ActionButton {
                        rect,
                        action: crate::keymap::Action::AgentSelect(index),
                        ..
                    } if *index == agent => Some(*rect),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("agent {agent} has no sidebar card"))
        };
        let card_0 = rect_of(&app, 0);
        let card_1 = rect_of(&app, 1);
        assert_eq!(card_0.height, 2);
        assert_eq!(card_1.height, 2);
        // Both rows of the selected card share the unfocused active surface.
        let buffer = terminal.backend().buffer();
        assert_eq!(
            buffer[(card_1.x + 1, card_1.y)].bg,
            theme::SIDEBAR_ACTIVE_BG
        );
        assert_eq!(
            buffer[(card_1.x + 1, card_1.y + 1)].bg,
            theme::SIDEBAR_ACTIVE_BG
        );

        // Clicking row 2 of card 0 selects agent 0.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            card_0.x + 3,
            card_0.y + 1,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(app.selected_agent, 0);
        assert!(app.ai_sidebar_focused);

        // Re-drawing with sidebar focused lifts the selected 2-row card background.
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let card_0 = rect_of(&app, 0);
        let buffer = terminal.backend().buffer();
        for y in [card_0.y, card_0.y + 1] {
            assert_eq!(buffer[(card_0.x + 1, y)].bg, theme::SIDEBAR_FOCUSED_BG);
            assert_eq!(buffer[(card_0.x, y)].symbol(), "▌", "rail spans both rows");
            assert_eq!(buffer[(card_0.x, y)].fg, theme::PRIMARY);
        }
    }

    #[test]
    fn native_card_keeps_native_label_when_active_model_label_names_an_acp_agent() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        let member = project.path().join("apps").join("teshi-cli");
        std::fs::create_dir_all(&member).unwrap();
        app.agents[0].member_dir = Some(member);
        app.installed_acp_agents
            .push(crate::acp_agents::InstalledAgent {
                id: "codex".into(),
                name: "Codex".into(),
                program: std::path::PathBuf::from("codex"),
                args: Vec::new(),
                env: Default::default(),
                env_from: Default::default(),
                ..Default::default()
            });
        app.active_model_label = Some("Codex".into());

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();

        let card = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AgentSelect(0),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("agent 0 card");
        let bottom: String = (card.x..card.right())
            .map(|x| terminal.backend().buffer()[(x, card.y + 1)].symbol())
            .collect();
        assert!(bottom.contains("apps/teshi-cli"), "{bottom}");
        assert!(bottom.contains("Native"), "{bottom}");
        assert!(!bottom.contains("Codex"), "{bottom}");
    }

    #[test]
    fn chat_code_blocks_register_independent_copy_hitboxes() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        let text = "~~~rust\nfn main() {}\n~~~\n\n~~~sh\necho hi\n~~~";
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::Assistant, text, None));
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
        terminal
            .draw(|frame| {
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
            })
            .unwrap();
        let mut hits = Vec::new();
        for region in &app.clickable_regions {
            if let ClickableRegion::ActionButton {
                rect,
                action:
                    crate::keymap::Action::AiCopyCodeBlock {
                        message_index,
                        block_index,
                    },
                ..
            } = region
            {
                hits.push((*message_index, *block_index, *rect));
            }
        }
        assert_eq!(hits.len(), 2, "one hitbox per fenced block");
        assert_eq!((hits[0].0, hits[0].1), (0, 0));
        assert_eq!((hits[1].0, hits[1].1), (0, 1));
        let label_width = crate::markdown::CODE_COPY_LABEL.width() as u16;
        assert!(hits.iter().all(|hit| hit.2.width == label_width));
        assert_ne!(hits[0].2.y, hits[1].2.y);
        let history = app.chat_history_rect.expect("chat renders");
        for region in &app.clickable_regions {
            if let ClickableRegion::ActionButton { rect, action, .. } = region
                && history.contains(ratatui::layout::Position::new(rect.x, rect.y))
            {
                assert!(
                    crate::app::is_chat_inline_control(action),
                    "a chat row hitbox must run its action instead of starting a selection: {action:?}"
                );
            }
        }
        let label = hits[0].2;
        let before = terminal.backend().buffer()[(label.x, label.y)].fg;
        assert_eq!(before, theme::MUTED);
        app.handle_mouse_event(
            crossterm::event::MouseEventKind::Moved,
            label.x + 1,
            label.y,
            crossterm::event::KeyModifiers::NONE,
        )
        .unwrap();
        terminal
            .draw(|frame| {
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
            })
            .unwrap();
        assert_eq!(
            terminal.backend().buffer()[(label.x, label.y)].fg,
            theme::PRIMARY,
            "hovering the copy label highlights it"
        );
    }

    #[test]
    fn chat_scrollbar_paints_one_solid_cell_and_highlights_on_hover() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        for index in 0..40 {
            app.agents[0].messages_mut().push(message(
                AiRole::Assistant,
                &format!("scrollable line {index}"),
                None,
            ));
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
        terminal
            .draw(|frame| {
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let width = buffer.area.width;
        let thumb: Vec<(u16, u16)> = buffer
            .content()
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.bg == theme::SCROLL_THUMB)
            .map(|(index, _)| ((index as u16) % width, (index as u16) / width))
            .collect();
        let (thumb_x, thumb_y) = *thumb.first().expect("a scrollbar thumb");
        assert!(
            !thumb
                .iter()
                .any(|(x, y)| *x == thumb_x + 1 && *y == thumb_y),
            "the thumb is one cell wide"
        );

        app.handle_mouse_event(
            crossterm::event::MouseEventKind::Moved,
            thumb_x,
            thumb_y,
            crossterm::event::KeyModifiers::NONE,
        )
        .unwrap();
        terminal
            .draw(|frame| {
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
            })
            .unwrap();
        assert_eq!(
            terminal.backend().buffer()[(thumb_x, thumb_y)].bg,
            theme::SCROLL_THUMB_HOVER,
            "hovering the bar lifts its thumb"
        );
    }

    #[test]
    fn chat_scrollbar_pages_on_track_click_and_drags_the_thumb() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        for index in 0..40 {
            app.agents[0].messages_mut().push(message(
                AiRole::Assistant,
                &format!("scrollable line {index}"),
                None,
            ));
        }
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
        let mut draw = |app: &mut crate::app::App| {
            terminal
                .draw(|frame| render_chat_panel(frame, app, frame.area(), true, ChatPlacement::Tab))
                .unwrap();
        };
        draw(&mut app);
        let bar = app.chat_scrollbar.expect("overflowing history draws a bar");
        let height = bar.rect.height as usize;
        let max_start = bar.total - height;
        let x = bar.rect.x;
        assert_eq!(app.agent().scroll_offset, 0);

        // Clicking the track above the thumb pages up by one viewport.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            x,
            bar.rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        app.handle_mouse_event(
            MouseEventKind::Up(MouseButton::Left),
            x,
            bar.rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(app.agent().scroll_offset, height);

        // Grabbing the thumb moves the transcript with the pointer.
        draw(&mut app);
        let start = max_start - app.agent().scroll_offset;
        let (thumb_pos, _) = crate::theme::scrollbar_thumb(
            bar.total,
            height,
            start,
            crate::theme::ScrollAxis::Vertical,
        )
        .unwrap();
        let grab_y = bar.rect.y + thumb_pos as u16;
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            x,
            grab_y,
            KeyModifiers::NONE,
        )
        .unwrap();
        app.handle_mouse_event(
            MouseEventKind::Drag(MouseButton::Left),
            x,
            bar.rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        app.handle_mouse_event(
            MouseEventKind::Up(MouseButton::Left),
            x,
            bar.rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(
            app.agent().scroll_offset,
            max_start,
            "dragging the thumb to the top shows the first row"
        );
        assert!(app.chat_scrollbar_grab.is_none());
    }

    #[test]
    fn composer_buttons_queue_complete_unicode_drafts_without_covering_the_input() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};
        for width in [20, 32, 48, 90, 120] {
            let (mut app, _project, _store) = activity_test_app();
            app.active_tab = crate::app::MainTab::Ai;
            app.ai_input_focused = true;
            app.agents[0].status = AiStatus::Waiting;
            let draft = "中文导航 first line\nsecond line with a long wrapped follow-up";
            app.agents[0].input.set_text(draft.to_string());
            app.agents[0].input.set_cursor(draft.chars().count());
            let mut terminal = Terminal::new(TestBackend::new(width, 22)).unwrap();
            terminal
                .draw(|frame| {
                    render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
                })
                .unwrap();
            let input = app
                .clickable_regions
                .iter()
                .find_map(|region| match region {
                    ClickableRegion::ChatInput { rect } => Some(*rect),
                    _ => None,
                })
                .unwrap();
            let button = app
                .clickable_regions
                .iter()
                .find_map(|region| match region {
                    ClickableRegion::ActionButton {
                        rect,
                        action: crate::keymap::Action::AiSendMessage,
                        ..
                    } => Some(*rect),
                    _ => None,
                });
            let cursor = terminal.get_cursor_position().unwrap();
            assert!(
                cursor.x < width - 1 && cursor.y < input.bottom() - 1,
                "cursor stays inside the composer after Unicode wrapping: {cursor:?}"
            );
            if let Some(button) = button {
                assert!(
                    cursor.x < button.x,
                    "cursor must not land in the send control"
                );
                assert!(
                    button.x >= input.right(),
                    "button must not cover editable cells at width {width}"
                );
                assert!(button.right() < width && button.y < 22);
                app.handle_mouse_event(
                    MouseEventKind::Down(MouseButton::Left),
                    button.x + 1,
                    button.y,
                    KeyModifiers::NONE,
                )
                .unwrap();
            } else {
                assert!(width < 30, "normal-width composers retain the send control");
                app.handle_action(crate::keymap::Action::AiSendMessage)
                    .unwrap();
            }
            assert_eq!(
                app.agent().chat.queue.front().map(String::as_str),
                Some(draft)
            );
            assert!(
                app.agent().messages().is_empty(),
                "queued text is not an already submitted turn"
            );
        }
    }

    #[test]
    fn tinted_user_blocks_and_green_answer_rails_preserve_selection_across_wraps() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().extend([
            message(
                AiRole::User,
                "中文导航 first **bold** line\nsecond line",
                None,
            ),
            message(AiRole::Assistant, "ANSWER_BODY", None),
        ]);
        app.agents[0].completed_answers.insert(1);
        for width in [24, 48, 80] {
            let projection = build_chat_projection(&app, width, 40, ChatPlacement::Tab);
            let rows: Vec<_> = projection
                .lines
                .iter()
                .enumerate()
                .filter(|(_, row)| row.source.as_ref().is_some_and(|source| source.block == 0))
                .collect();
            assert!(!rows.is_empty());
            for (_, row) in &rows {
                assert_eq!(row.line.spans[0].content, RAIL);
                assert!(
                    row.line
                        .spans
                        .iter()
                        .skip(1)
                        .all(|span| span.style.bg == Some(theme::CHAT_USER_BG))
                );
            }
            let (first, row) = rows.first().unwrap();
            let start = projection
                .anchor_at(*first, row.source.as_ref().unwrap().display_start)
                .unwrap();
            let (last, row) = rows.last().unwrap();
            let end = projection
                .anchor_at(*last, row.source.as_ref().unwrap().display_end)
                .unwrap();
            let selection = ChatSelection {
                agent_id: 0,
                anchor: start,
                focus: end,
            };
            assert_eq!(
                projection.selected_text(selection).as_deref(),
                Some("中文导航 first bold line\nsecond line")
            );
            let answer = projection
                .lines
                .iter()
                .find(|row| line_text(&row.line).contains("ANSWER_BODY"))
                .unwrap();
            assert_eq!(answer.line.spans[0].content, RAIL, "finished answer bar");
            assert_eq!(
                answer.line.spans[0].style.fg,
                Some(theme::SUCCESS),
                "finished answer bar colour"
            );
        }
    }

    #[test]
    fn test_focused_composer_paints_block_cursor_at_caret() {
        use ratatui::{Terminal, backend::TestBackend};

        fn cursor_cells(
            terminal: &mut Terminal<TestBackend>,
            app: &mut App,
        ) -> Vec<((u16, u16), String)> {
            terminal
                .draw(|frame| render_chat_panel(frame, app, frame.area(), true, ChatPlacement::Tab))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let area = buffer.area;
            (area.top()..area.bottom())
                .flat_map(|y| (area.left()..area.right()).map(move |x| (x, y)))
                .filter(|&position| buffer[position].bg == theme::CURSOR_BG)
                .map(|position| (position, buffer[position].symbol().to_string()))
                .collect()
        }

        let (mut app, _project, _store) = activity_test_app();
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();

        // Cases: (draft, caret, expected glyphs under the block). An empty
        // focused composer paints the caret over the first placeholder cell.
        let placeholder_head = crate::i18n::t("chat.composer.placeholder")
            .chars()
            .next()
            .expect("placeholder")
            .to_string();
        let cases: [(&str, usize, Vec<&str>); 4] = [
            ("", 0, vec![placeholder_head.as_str()]),
            ("ab", 1, vec!["b"]),
            ("ab", 2, vec![" "]),
            ("a中", 1, vec!["中", " "]),
        ];
        for (draft, caret, expected) in cases {
            app.ai_input_focused = true;
            app.agent_mut().input.set_text(draft.to_string());
            app.agent_mut().input.set_cursor(caret);
            let cells = cursor_cells(&mut terminal, &mut app);
            let glyphs: Vec<&str> = cells.iter().map(|(_, glyph)| glyph.as_str()).collect();
            assert_eq!(glyphs, expected, "block cursor for {draft:?} at {caret}");
            assert_eq!(
                terminal.get_cursor_position().unwrap(),
                cells[0].0.into(),
                "the hardware cursor stays on the block for IME anchoring"
            );
        }

        // A fresh backend: diff rendering skips wide-glyph continuation cells,
        // so a reused test buffer would keep the previous frame's block.
        app.ai_input_focused = false;
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        let cells = cursor_cells(&mut terminal, &mut app);
        assert!(
            cells.is_empty(),
            "an unfocused composer shows no caret: {cells:?}"
        );
    }

    #[test]
    fn empty_composer_shows_placeholder_trigger_chips_and_newline_hint() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = true;
        app.agent_mut().input.set_text(String::new());

        let mut terminal = Terminal::new(TestBackend::new(100, 16)).unwrap();
        terminal
            .draw(|frame| {
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let area = buffer.area;
        let rows: Vec<String> = (area.top()..area.bottom())
            .map(|y| {
                (area.left()..area.right())
                    .map(|x| buffer[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect();
        let joined = rows.join("\n");
        assert!(
            joined.contains(crate::i18n::t("chat.composer.placeholder")),
            "empty composer shows muted placeholder: {joined}"
        );
        assert!(
            joined.contains(crate::i18n::t("chat.composer.trigger.acp")),
            "empty composer shows # ACP chip: {joined}"
        );
        assert!(
            joined.contains(crate::i18n::t("chat.composer.trigger.model")),
            "empty composer shows $ Model chip: {joined}"
        );
        assert!(
            joined.contains(crate::i18n::t("chat.composer.trigger.slash")),
            "empty composer shows / Command chip: {joined}"
        );
        assert!(
            joined.contains(crate::i18n::t("chat.composer.newline_hint")),
            "empty composer shows newline hint: {joined}"
        );

        let chip_actions: Vec<_> = app
            .clickable_regions
            .iter()
            .filter_map(|region| match region {
                ClickableRegion::ActionButton { action, .. } => Some(action.clone()),
                _ => None,
            })
            .collect();
        assert!(
            chip_actions.contains(&crate::keymap::Action::AiSendChar('#')),
            "empty # chip is clickable: {chip_actions:?}"
        );
        assert!(
            chip_actions.contains(&crate::keymap::Action::AiSendChar('$')),
            "empty $ chip is clickable: {chip_actions:?}"
        );
        assert!(
            chip_actions.contains(&crate::keymap::Action::AiSendChar('/')),
            "empty / chip is clickable: {chip_actions:?}"
        );

        app.agent_mut().input.set_text("hello".to_string());
        terminal
            .draw(|frame| {
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let typed: String = (area.top()..area.bottom())
            .flat_map(|y| (area.left()..area.right()).map(move |x| (x, y)))
            .map(|(x, y)| buffer[(x, y)].symbol().to_string())
            .collect();
        assert!(
            typed.contains("hello"),
            "typed draft replaces discovery copy: {typed}"
        );
        assert!(
            !typed.contains(crate::i18n::t("chat.composer.placeholder")),
            "placeholder hides after typing: {typed}"
        );
        assert!(
            !typed.contains(crate::i18n::t("chat.composer.trigger.acp")),
            "trigger chips hide after typing: {typed}"
        );
    }

    #[test]
    fn mobile_ai_composer_leaves_empty_draft_blank() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agent_mut().input.set_text(String::new());
        for width in [40, 68, 80, 91] {
            let mut terminal = Terminal::new(TestBackend::new(width, 28)).unwrap();
            terminal
                .draw(|frame| crate::ui::render(frame, &mut app))
                .unwrap();
            app.handle_action(crate::keymap::Action::AgentSelect(app.selected_agent))
                .unwrap();
            app.ai_input_focused = true;
            for status in [AiStatus::Idle, AiStatus::Waiting] {
                app.agent_mut().status = status;
                terminal
                    .draw(|frame| crate::ui::render(frame, &mut app))
                    .unwrap();
                let (text_area, _) = app.chat_input_text_rect.expect("composer text area");
                assert!(text_area.width > 0);
                let buffer = terminal.backend().buffer();
                let y = text_area.top();
                assert!(
                    (text_area.left()..text_area.right()).all(|x| buffer[(x, y)].symbol() == " "),
                    "empty draft should be blank at {width} columns while {status:?}"
                );
                let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
                assert!(!row.contains(crate::i18n::t("chat.composer.newline_hint")));
            }
        }
    }

    #[test]
    fn composer_selection_paints_the_editor_selection_fill() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = true;
        app.agent_mut().input.set_text("abcdefgh".to_string());
        app.agent_mut().input.set_cursor(0);
        for _ in 0..4 {
            app.agent_mut().input.move_right(true);
        }
        assert_eq!(app.agent().input.selected_text().as_deref(), Some("abcd"));

        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        terminal
            .draw(|frame| {
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let selected = (0..20)
            .flat_map(|y| (0..80).map(move |x| (x, y)))
            .filter(|&(x, y)| buffer[(x, y)].bg == crate::theme::EDITOR_SELECTION_BG)
            .count();
        assert!(
            selected >= 4,
            "the composer selection is visible: {selected} cells"
        );
    }

    #[test]
    fn chat_selection_uses_plain_message_projection_across_wrap_widths() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::Assistant,
            content: "Answer **with** CJK 内容 and a long tail".into(),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: None,
        });

        let narrow = build_chat_projection(&app, 24, 20, ChatPlacement::Tab);
        let selectable_lines: Vec<_> = narrow
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.source.as_ref().is_some_and(|source| source.block == 0))
            .collect();
        let (first_index, first_line) = selectable_lines
            .first()
            .expect("assistant body should be selectable");
        let (last_index, last_line) = selectable_lines
            .last()
            .expect("wrapped assistant body should remain selectable");
        let first_source = first_line.source.as_ref().unwrap();
        let last_source = last_line.source.as_ref().unwrap();
        let start = narrow
            .anchor_at(*first_index, first_source.display_start)
            .unwrap();
        let end = narrow
            .anchor_at(*last_index, last_source.display_end)
            .unwrap();
        let selection = ChatSelection {
            agent_id: 0,
            anchor: start,
            focus: end,
        };
        assert_eq!(
            narrow.selected_text(selection).as_deref(),
            Some("Answer with CJK 内容 and a long tail")
        );
        assert!(
            narrow
                .highlighted_line(*first_index, Some(selection))
                .spans
                .iter()
                .any(|span| span.style.bg == Some(theme::CURSOR_BG))
        );

        let wide = build_chat_projection(&app, 80, 20, ChatPlacement::Tab);
        assert!(wide.selection_valid(selection));
        assert_eq!(
            wide.selected_text(selection).as_deref(),
            Some("Answer with CJK 内容 and a long tail")
        );
    }

    #[test]
    fn chat_selection_covers_compressed_wide_table_rows() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::Assistant,
            content: "| 路径 | 大小 | 说明 |\n| --- | --- | --- |\n| ~/.cache/incremental | 57 GB | 开发编译缓存，清理 incremental 前是 92G，可删除 |\n".into(),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: None,
        });

        // 40 columns leave a 38-cell body: far below the table's natural
        // width, so the renderer compresses columns and wraps cells.
        let projection = build_chat_projection(&app, 40, 60, ChatPlacement::Tab);
        let table_rows: Vec<_> = projection
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                let text = line_text(&line.line);
                text.contains('┌') || text.contains('├') || text.contains('└') || text.contains('│')
            })
            .collect();
        assert!(
            table_rows.len() >= 5,
            "the compressed table should still draw its borders: {} rows",
            table_rows.len()
        );
        for (_, line) in &table_rows {
            assert!(
                line.source.is_some(),
                "compressed table row must stay selectable: {:?}",
                line_text(&line.line)
            );
        }

        let (first_index, first_line) = table_rows.first().unwrap();
        let (last_index, last_line) = table_rows.last().unwrap();
        let selection = ChatSelection {
            agent_id: 0,
            anchor: projection
                .anchor_at(
                    *first_index,
                    first_line.source.as_ref().unwrap().display_start,
                )
                .unwrap(),
            focus: projection
                .anchor_at(*last_index, last_line.source.as_ref().unwrap().display_end)
                .unwrap(),
        };
        let copied = projection
            .selected_text(selection)
            .expect("a drag across the compressed table must copy");
        assert!(
            copied.starts_with('┌'),
            "copy starts at the top border: {copied}"
        );
        assert!(copied.contains('└'), "copy ends at the bottom border");
        // WYSIWYG: every visible table row must be contained in the copy,
        // even though wrapped cells split text across rows.
        for (_, line) in &table_rows {
            let full = line_text(&line.line);
            let visible = full
                .strip_prefix(RAIL)
                .or_else(|| full.strip_prefix(QUIET_RAIL))
                .unwrap_or(full.as_str())
                .trim_end();
            assert!(
                copied.contains(visible),
                "screen row must be selectable verbatim: {visible:?}"
            );
        }
    }

    #[test]
    fn chat_selection_keeps_natural_table_copy_unchanged() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::Assistant,
            content: "| A | B | Note |\n| --- | --- | --- |\n| 1 | 2 | x |\n".into(),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: None,
        });

        // 80 columns: the table fits naturally, so the copy keeps the exact
        // rendered box without any compression.
        let projection = build_chat_projection(&app, 80, 20, ChatPlacement::Tab);
        let table_rows: Vec<_> = projection
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                let text = line_text(&line.line);
                text.contains('┌') || text.contains('├') || text.contains('└') || text.contains('│')
            })
            .collect();
        assert_eq!(
            table_rows.len(),
            5,
            "the natural table has five border rows"
        );
        for (_, line) in &table_rows {
            assert!(line.source.is_some(), "natural table rows stay selectable");
        }

        let (first_index, first_line) = table_rows.first().unwrap();
        let (last_index, last_line) = table_rows.last().unwrap();
        let selection = ChatSelection {
            agent_id: 0,
            anchor: projection
                .anchor_at(
                    *first_index,
                    first_line.source.as_ref().unwrap().display_start,
                )
                .unwrap(),
            focus: projection
                .anchor_at(*last_index, last_line.source.as_ref().unwrap().display_end)
                .unwrap(),
        };
        // The `| --- |` separator row contributes three cells per column, so
        // narrow columns never drop below that.
        assert_eq!(
            projection.selected_text(selection).as_deref(),
            Some(
                "┌─────┬─────┬──────┐\n│ A   │ B   │ Note │\n├─────┼─────┼──────┤\n│ 1   │ 2   │ x    │\n└─────┴─────┴──────┘"
            )
        );
    }

    #[test]
    fn chat_selection_covers_table_list_fallback_rows() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::Assistant,
            content: "| 路径 | 大小 | 说明 |\n| --- | --- | --- |\n| ~/.cache/incremental | 57 GB | 开发编译缓存，清理 incremental 前是 92G，可删除 |\n".into(),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: None,
        });

        // 20 columns leave an 18-cell body: below the three-cells-per-column
        // floor, so the table degrades to a "label: value" list.
        let projection = build_chat_projection(&app, 20, 60, ChatPlacement::Tab);
        let body_rows: Vec<_> = projection
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.source.as_ref().is_some_and(|source| source.block == 0))
            .collect();
        let label_rows: Vec<_> = body_rows
            .iter()
            .copied()
            .filter(|(_, line)| {
                let text = line_text(&line.line);
                text.contains("路径:") || text.contains("大小:") || text.contains("说明:")
            })
            .collect();
        assert_eq!(label_rows.len(), 3, "each cell becomes one label row");
        for (_, line) in &label_rows {
            assert!(line.source.is_some(), "fallback rows stay selectable");
        }

        // Drag from the first label row to the last body row: wrapped values
        // still copy as whole "label: value" lines, not fragments.
        let (first_index, first_line) = label_rows.first().unwrap();
        let (last_index, last_line) = body_rows.last().unwrap();
        let selection = ChatSelection {
            agent_id: 0,
            anchor: projection
                .anchor_at(
                    *first_index,
                    first_line.source.as_ref().unwrap().display_start,
                )
                .unwrap(),
            focus: projection
                .anchor_at(*last_index, last_line.source.as_ref().unwrap().display_end)
                .unwrap(),
        };
        let copied = projection
            .selected_text(selection)
            .expect("fallback rows must be copyable");
        assert!(copied.contains("路径: ~/.cache/incremental"));
        assert!(copied.contains("大小: 57 GB"));
        assert!(copied.contains("说明: 开发编译缓存"));
    }

    #[test]
    fn chat_selection_reconstructs_source_newlines_and_reverse_drags() {
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().extend([
            AiChatMessage {
                role: AiRole::Assistant,
                content: "first\nsecond".into(),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: None,
            },
            AiChatMessage {
                role: AiRole::Assistant,
                content: "third **answer**".into(),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: None,
            },
        ]);

        let projection = build_chat_projection(&app, 40, 30, ChatPlacement::Tab);
        let (first_index, first_line) = projection
            .lines
            .iter()
            .enumerate()
            .find(|(_, line)| line.source.as_ref().is_some_and(|source| source.block == 0))
            .expect("first assistant body should be selectable");
        let (last_index, last_line) = projection
            .lines
            .iter()
            .enumerate()
            .rfind(|(_, line)| line.source.as_ref().is_some_and(|source| source.block == 1))
            .expect("last assistant body should be selectable");
        let first_source = first_line.source.as_ref().unwrap();
        let last_source = last_line.source.as_ref().unwrap();
        let start = projection
            .anchor_at(first_index, first_source.display_start)
            .unwrap();
        let end = projection
            .anchor_at(last_index, last_source.display_end)
            .unwrap();
        let selection = ChatSelection {
            agent_id: 0,
            anchor: start,
            focus: end,
        };
        assert_eq!(
            projection.selected_text(selection).as_deref(),
            Some("first\nsecond\n\nthird answer")
        );
        assert_eq!(
            projection
                .selected_text(ChatSelection {
                    agent_id: 0,
                    anchor: end,
                    focus: start,
                })
                .as_deref(),
            Some("first\nsecond\n\nthird answer")
        );
    }

    #[test]
    fn chat_selection_mouse_anchor_matches_rendered_cell() {
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agents[0].messages_mut().extend([
            AiChatMessage {
                role: AiRole::User,
                content: "first response".into(),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: None,
            },
            AiChatMessage {
                role: AiRole::Assistant,
                content: "WRAPPED_REPLY_01".into(),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                source: None,
                activity: None,
                timestamp_ms: None,
            },
        ]);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let marker = "WRAPPED_REPLY_01";
        let (x, y) = (0..100)
            .flat_map(|x| (0..30).map(move |y| (x, y)))
            .find(|&(x, y)| {
                let row: String = (0..100)
                    .map(|column| terminal.backend().buffer()[(column, y)].symbol())
                    .collect();
                row.get(x as usize..)
                    .is_some_and(|suffix| suffix.starts_with(marker))
            })
            .expect("assistant marker must be rendered");
        assert!(
            app.chat_history_rect
                .expect("chat history rect")
                .contains(ratatui::layout::Position::new(x, y))
        );
        assert!(chat_anchor_at(&app, x, y).is_some());
        app.model_panel_active = true;
        app.handle_mouse_event(
            crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            x,
            y,
            crossterm::event::KeyModifiers::NONE,
        )
        .unwrap();
        assert!(app.chat_selection.is_none());
        app.model_panel_active = false;
        app.handle_mouse_event(
            crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
            x,
            y,
            crossterm::event::KeyModifiers::NONE,
        )
        .unwrap();
        assert!(app.chat_selection.is_some());
    }

    fn assert_reply_color(app: &App, text: &str, expected: ratatui::style::Color) {
        // A finished answer switches to the green bar; anything else keeps the quiet guide.
        let (glyph, rail_color) = if expected == theme::SUCCESS {
            (RAIL, theme::SUCCESS)
        } else {
            (QUIET_RAIL, theme::BORDER)
        };
        let rows = build_chat_lines(app, 100, 60, ChatPlacement::Tab);
        let texts = row_texts(&rows);
        let indices: Vec<_> = texts
            .iter()
            .enumerate()
            .filter(|(_, row)| row.contains(text))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(indices.len(), 1, "reply must occur once: {texts:?}");
        let index = indices[0];
        assert_eq!(rows[index].spans[0].content, glyph, "reply rail glyph");
        assert_eq!(
            rows[index].spans[0].style.fg,
            Some(rail_color),
            "reply rail colour"
        );
        let header = (0..index)
            .rev()
            .find(|i| texts[*i].contains("Teshi"))
            .unwrap();
        assert_eq!(rows[header].spans[0].content, glyph, "header rail glyph");
        assert_eq!(
            rows[header].spans[0].style.fg,
            Some(rail_color),
            "header rail colour"
        );
        let header_span = rows[header]
            .spans
            .iter()
            .find(|span| span.content.contains("Teshi"))
            .expect("Teshi role header span");
        assert_eq!(header_span.style.fg, Some(expected), "header text");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 60)).unwrap();
        terminal
            .draw(|frame| frame.render_widget(Paragraph::new(Text::from(rows)), frame.area()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(
            buffer[(0, index as u16)].fg,
            rail_color,
            "rendered reply rail"
        );
        assert_eq!(
            buffer[(0, header as u16)].fg,
            rail_color,
            "rendered header rail"
        );
    }

    #[test]
    fn native_stream_completion_failure_and_cancellation_match_feature_styles() {
        use teshi_engine::llm::LlmEvent;
        for ending in ["normal", "failure", "cancellation"] {
            let (mut app, _project, _store) = activity_test_app();
            let (tx, rx) = std::sync::mpsc::channel();
            app.agents[0]
                .backend
                .attach_model_event_receiver_for_tests(rx);
            app.agents[0].backend.start().unwrap();
            app.agents[0].status = AiStatus::Waiting;
            tx.send(LlmEvent::Chunk {
                content: "Partial result".into(),
            })
            .unwrap();
            app.poll_llm_events();
            assert_reply_color(&app, "Partial result", theme::MUTED);
            match ending {
                "normal" => tx
                    .send(LlmEvent::Done {
                        full_text: "Partial result".into(),
                        reasoning_content: None,
                        input_tokens: None,
                        output_tokens: None,
                        model: "controlled".into(),
                        finish_reason: Some("stop".into()),
                    })
                    .unwrap(),
                "failure" => tx
                    .send(LlmEvent::Error {
                        message: "controlled failure".into(),
                    })
                    .unwrap(),
                _ => app.handle_action(crate::keymap::Action::AiCancel).unwrap(),
            }
            app.poll_llm_events();
            assert_reply_color(
                &app,
                "Partial result",
                if ending == "normal" {
                    theme::SUCCESS
                } else {
                    theme::MUTED
                },
            );
            if ending == "cancellation" {
                let rows = row_texts(&build_chat_lines(&app, 100, 60, ChatPlacement::Tab));
                assert!(
                    !rows.iter().any(|row| row.contains("[cancelled")),
                    "cancelled turn must not render [cancelled]: {rows:?}"
                );
                assert!(
                    rows.iter()
                        .any(|row| row.contains(crate::i18n::t("chat.continue_button"))),
                    "cancelled turn should render inline Continue button: {rows:?}"
                );
            }
        }
    }

    fn poll_activity_until(app: &mut App, condition: impl Fn(&App) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.poll_llm_events();
            if condition(app) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "activity timed out: {}",
                app.status
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn acp_stream_tools_completion_and_interruptions_match_feature_styles() {
        use teshi_agent::backend::{AgentBackendKind, AgentBackendStatus};
        use teshi_agent_runtime::backend::{AcpBackendConfig, AgentBackendRuntime};
        for mode in [
            "visual_success",
            "visual_failed",
            "visual_cancelled",
            "visual_no_final",
        ] {
            let (mut app, project, _store) = activity_test_app();
            let gate = project.path().join("gate");
            let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
            let config = AcpBackendConfig::new(teshi_acp::AcpAgentCommand {
                program: if cfg!(windows) { "python" } else { "python3" }.into(),
                args: vec![script.to_string_lossy().into_owned(), mode.into()],
                cwd: project.path().into(),
                env: [(
                    "TESHI_ACTIVITY_GATE".into(),
                    gate.to_string_lossy().into_owned(),
                )]
                .into(),
            });
            app.agents[0].backend = AgentBackendRuntime::new(AgentBackendKind::Acp, 2);
            app.agents[0].backend.configure_acp(config).unwrap();
            app.agents[0].backend.start().unwrap();
            app.agents[0].status = AiStatus::Waiting;
            app.agents[0]
                .backend
                .submit_turn(
                    None,
                    vec![teshi_core::llm::ChatMessage::text("user", "Inspect")],
                    None,
                )
                .unwrap();
            poll_activity_until(&mut app, |app| !app.agent().partial_response().is_empty());
            assert_reply_color(&app, "I will inspect the project", theme::MUTED);
            std::fs::write(gate.with_extension("tools"), "continue").unwrap();
            if mode == "visual_success" {
                poll_activity_until(&mut app, |app| {
                    app.agent().partial_response() == "Inspection finished"
                });
                assert_reply_color(&app, "I will inspect the project", theme::MUTED);
                assert_reply_color(&app, "Inspection finished", theme::MUTED);
                std::fs::write(gate.with_extension("finish"), "continue").unwrap();
            }
            poll_activity_until(&mut app, |app| {
                app.agent().backend.status() != AgentBackendStatus::Running
            });
            assert_reply_color(&app, "I will inspect the project", theme::MUTED);
            if mode == "visual_success" || mode == "visual_no_final" {
                let rows = row_texts(&build_chat_lines(&app, 100, 60, ChatPlacement::Tab));
                let progress = rows
                    .iter()
                    .position(|row| row.contains("I will inspect the project"))
                    .unwrap();
                let tool = rows
                    .iter()
                    .position(|row| row.contains("▸ Read project"))
                    .unwrap();
                assert!(progress < tool, "{rows:?}");
                assert_eq!(
                    app.agent()
                        .messages()
                        .iter()
                        .filter(|m| m.tool_call_id.as_deref() == Some("read-project"))
                        .count(),
                    1
                );
                if mode == "visual_success" {
                    assert_reply_color(&app, "Inspection finished", theme::SUCCESS);
                    assert!(
                        tool < rows
                            .iter()
                            .position(|row| row.contains("Inspection finished"))
                            .unwrap()
                    );
                } else {
                    assert!(!rows.iter().any(|row| row.contains("Inspection finished")));
                }
            }
        }
    }

    fn row_texts(rows: &[Line<'_>]) -> Vec<String> {
        rows.iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn test_wrap_line_to_width_table() {
        let cases: &[(&str, usize, &[&str])] = &[
            ("hello world", 5, &["hello ", "world"]),
            ("abcdef", 3, &["abc", "def"]),
            ("short", 10, &["short"]),
            ("你好世界", 5, &["你好", "世界"]),
            ("ab 你好世界", 4, &["ab ", "你好", "世界"]),
            ("", 4, &[""]),
            ("unchanged text", 0, &["unchanged text"]),
        ];
        for (input, width, expected) in cases {
            let rows = wrap_line_to_width(Line::raw(*input), *width);
            assert_eq!(
                row_texts(&rows),
                expected.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                "input {input:?} at width {width}"
            );
            if *width > 0 {
                for row in &rows {
                    assert!(row.width() <= *width + 1, "row too wide: {row:?}");
                }
            }
        }
    }

    #[test]
    fn test_wrap_keeps_a_leading_badge_with_its_content() {
        // doc-101: a badge followed by a run with no interior whitespace (a CJK
        // title) used to break right after the badge and draw it alone.
        let badge = |title: &str| {
            Line::from(vec![
                Span::styled("✓ ", Style::default()),
                Span::raw(title.to_string()),
            ])
        };
        assert_eq!(
            row_texts(&wrap_line_to_width(badge("你好"), 4)),
            vec!["✓ 你", "好"]
        );
        assert_eq!(
            row_texts(&wrap_line_to_width(badge("创建新的"), 6)),
            vec!["✓ 创建", "新的"]
        );
    }

    #[test]
    fn test_wrap_line_to_width_preserves_span_styles() {
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let line = Line::from(vec![Span::styled("abcd", bold), Span::raw("ef")]);
        let rows = wrap_line_to_width(line, 3);
        assert_eq!(row_texts(&rows), vec!["abc", "def"]);
        assert_eq!(rows[0].spans[0].style, bold);
        assert_eq!(rows[1].spans[0].content, "d");
        assert_eq!(rows[1].spans[0].style, bold);
        assert_eq!(rows[1].spans[1].style, Style::default());
    }

    #[test]
    fn test_wrap_line_to_width_pads_background_lines() {
        let bg = Style::default().bg(theme::BLOCK_BG);
        let rows = wrap_line_to_width(Line::from("abcdefg").style(bg), 5);
        assert_eq!(rows.len(), 2);
        for row in &rows {
            assert_eq!(row.width(), 5, "background row not padded: {row:?}");
            assert_eq!(row.style, Style::default(), "line style folded into spans");
            assert!(row.spans.iter().all(|s| s.style.bg == bg.bg));
        }
    }

    #[test]
    fn test_push_railed_prefixes_every_wrapped_row() {
        let mut out = Vec::new();
        let long = Line::raw("one two three four five six seven");
        push_railed(&mut out, vec![long], RailKind::User, 12);
        assert!(out.len() > 1, "expected wrapping, got {out:?}");
        for row in &out {
            assert_eq!(row.spans[0].content, RAIL);
            assert_eq!(row.spans[0].style.fg, Some(theme::ACCENT));
            assert!(row.width() <= 12 + 1, "row too wide: {row:?}");
        }
    }

    #[test]
    fn test_chat_panel_long_message_keeps_rail_on_wrapped_rows() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();
        let feature = project.path().join("sample.feature");
        std::fs::write(&feature, "Feature: Sample\n").unwrap();
        let mut app = App::from_file(
            &feature,
            crate::config::load_config().unwrap(),
            store.path().to_path_buf(),
        )
        .unwrap();
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::User,
            content: "word ".repeat(30),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: None,
        });

        let mut terminal = Terminal::new(TestBackend::new(40, 24)).unwrap();
        terminal
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
            .unwrap();
        let buffer = terminal.backend().buffer();

        // Panel border (x=0) + 1 column of padding puts the rail at x=2.
        let rail_x = 2;
        let message_rows: Vec<u16> = (0..buffer.area.height)
            .filter(|&y| {
                let row: String = (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect();
                row.contains("word") || row.contains("You")
            })
            .collect();
        assert!(
            message_rows.len() > 2,
            "message should wrap across several rows, got {message_rows:?}"
        );
        for y in message_rows {
            assert_eq!(buffer[(rail_x, y)].symbol(), "▌", "row {y} missing rail");
            assert_eq!(buffer[(rail_x, y)].fg, theme::ACCENT);
        }
    }

    #[test]
    fn reasoning_and_acp_tool_status_are_visible_in_chat_history() {
        let project = tempfile::tempdir().unwrap();
        let store = tempfile::tempdir().unwrap();
        teshi_engine::initialize_requirement_store(store.path()).unwrap();
        let feature = project.path().join("sample.feature");
        std::fs::write(&feature, "Feature: Sample\n").unwrap();
        let mut app = App::from_file(
            &feature,
            crate::config::load_config().unwrap(),
            store.path().to_path_buf(),
        )
        .unwrap();
        let thought = AiChatMessage {
            activity: None,
            role: AiRole::Assistant,
            content: "Answer".into(),
            reasoning_content: Some("Inspecting the project".into()),
            source: None,
            tool_calls: None,
            tool_call_id: None,
            timestamp_ms: None,
        };
        let tool = AiChatMessage {
            activity: None,
            role: AiRole::Assistant,
            content: "Read project".into(),
            reasoning_content: Some("completed".into()),
            source: Some("acp_activity".into()),
            tool_calls: None,
            tool_call_id: Some("read-1".into()),
            timestamp_ms: None,
        };
        app.agents[0].messages_mut().extend([thought, tool]);
        let (tx, rx) = std::sync::mpsc::channel();
        app.agents[0]
            .backend
            .attach_model_event_receiver_for_tests(rx);
        app.agents[0].backend.start().unwrap();
        tx.send(teshi_engine::llm::LlmEvent::ReasoningChunk {
            content: "Live reasoning before completion".into(),
        })
        .unwrap();
        app.poll_llm_events();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(72, 24)).unwrap();
        terminal
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let screen = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        for expected in [
            "Thought: Inspecting the project",
            "Answer",
            "▸ Read project",
            "Thinking (8 tokens)",
        ] {
            assert!(screen.contains(expected), "Missing {expected}: {screen}");
        }
        assert!(
            !screen.contains("Live reasoning before completion"),
            "Collapsed live thinking should show token progress instead of raw tail: {screen}"
        );
        app.handle_action(crate::keymap::Action::AiToggleThought(usize::MAX))
            .unwrap();
        terminal
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let expanded_screen = (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            expanded_screen.contains("Live reasoning before completion"),
            "Expanded live thinking must show body: {expanded_screen}"
        );
    }

    #[test]
    fn a_turn_keeps_one_guide_column_and_ends_on_the_green_answer_bar() {
        let (mut app, _project, _store) = activity_test_app();
        let mut thought = message(AiRole::Assistant, "", Some("acp_reasoning"));
        thought.reasoning_content = Some("FIRST_THOUGHT\nSECOND_THOUGHT".into());
        let mut call = message(AiRole::Assistant, "Read project", Some("acp_activity"));
        call.reasoning_content = Some("completed".into());
        call.tool_call_id = Some("read-1".into());
        app.agents[0].activity_details_expanded = true;
        app.agents[0].messages_mut().extend([
            message(AiRole::User, "QUESTION", None),
            thought,
            call,
            message(AiRole::Assistant, "ANSWER", None),
        ]);
        app.agents[0].completed_answers.insert(3);

        let lines = build_chat_lines(&app, 72, 40, ChatPlacement::Tab);
        let rows = row_texts(&lines);
        let answer = rows
            .iter()
            .position(|row| row.contains("ANSWER"))
            .expect("finished answer row");
        assert_eq!(
            lines[answer].spans[0].content, RAIL,
            "the finished answer opens the green bar: {rows:?}"
        );
        assert_eq!(
            lines[answer].spans[0].style.fg,
            Some(theme::SUCCESS),
            "the finished answer bar is green"
        );
        let first = rows
            .iter()
            .position(|row| row.starts_with(QUIET_RAIL))
            .unwrap();
        let last = rows[..answer]
            .iter()
            .rposition(|row| row.starts_with(QUIET_RAIL))
            .unwrap();
        assert!(
            first > 0 && rows[first - 1].is_empty(),
            "a turn opens after an empty gap: {rows:?}"
        );
        assert!(
            rows[first..=last].iter().all(|row| !row.is_empty()),
            "the guide breaks inside a turn: {rows:?}"
        );
        assert!(
            rows[first..=last]
                .iter()
                .all(|row| row.starts_with(QUIET_RAIL)),
            "every activity row of a turn sits on the guide: {rows:?}"
        );
    }

    #[test]
    fn tool_results_sit_on_the_guide() {
        let mut result = message(AiRole::Tool, "first line\nsecond line", None);
        result.tool_call_id = Some("read-1".into());
        let mut out = Vec::new();
        push_tool_result(&mut out, &result, 40);
        assert_eq!(out.len(), 3);
        assert!(
            row_texts(&out)
                .iter()
                .all(|row| row.starts_with(QUIET_RAIL)),
            "tool results indent from the guide: {:?}",
            row_texts(&out)
        );
    }

    #[test]
    fn compact_activity_keeps_status_and_expands_full_unicode_title() {
        let title = "Read 项目目录 with a very long command and all its arguments";
        let tool = AiChatMessage {
            activity: None,
            role: AiRole::Assistant,
            content: title.into(),
            reasoning_content: Some("failed".into()),
            source: Some("acp_activity".into()),
            tool_calls: None,
            tool_call_id: Some("read".into()),
            timestamp_ms: None,
        };
        let mut compact = Vec::new();
        push_activity_group(&mut compact, &[&tool], 34, false, false, None);
        let compact_text = row_texts(&compact).join("\n");
        assert!(compact_text.contains("Failed"));
        assert!(compact_text.contains('…'));
        assert!(!compact_text.contains("all its arguments"));
        assert!(compact.iter().all(|line| line.width() <= 34));
        let mut expanded = Vec::new();
        push_activity_group(&mut expanded, &[&tool], 100, true, false, None);
        let expanded_text = row_texts(&expanded).join("\n");
        assert!(expanded_text.contains(title), "{expanded_text}");
        assert!(
            expanded.iter().skip(1).all(starts_with_inner_guide),
            "expanded tool rows carry the inner guide: {expanded_text}"
        );
        let mut thoughts = Vec::new();
        push_thinking(&mut thoughts, "First line\nSecond line", 72, false);
        assert_eq!(thoughts.len(), 1);
        assert_eq!(thoughts[0].spans[0].style.fg, Some(theme::BORDER));
        assert_eq!(thoughts[0].spans[1].style.fg, Some(theme::MUTED));
        assert_eq!(thoughts[0].spans[2].style.fg, Some(theme::PRIMARY));
        assert_eq!(thoughts[0].spans[3].style.fg, Some(theme::MUTED));
        thoughts.clear();
        push_thinking(&mut thoughts, "First line\nSecond line", 72, true);
        assert_eq!(thoughts.len(), 3);
        assert_eq!(thoughts[0].spans[2].style.fg, Some(theme::PRIMARY));
        assert!(thoughts.iter().skip(1).all(starts_with_inner_guide));
    }

    #[test]
    fn expanded_single_tool_avoids_duplicate_header_and_orphan_tool_name() {
        let (mut app, project, _store) = activity_test_app();
        let root = project.path();
        let abs_file = root.join("crates/teshi-tui/src/ui/chat.rs");

        let mut search = message(AiRole::Assistant, "grep", Some("acp_activity"));
        search.reasoning_content = Some("completed".into());
        search.activity = Some(teshi_agent::backend::ToolActivityInfo {
            kind: Some("search".into()),
            input: Some(serde_json::json!({
                "pattern": "fn push_railed|fn wrap_line_to_width|fn push_wrapped"
            })),
            locations: vec![],
        });

        let mut read = message(AiRole::Assistant, "read", Some("acp_activity"));
        read.reasoning_content = Some("completed".into());
        read.activity = Some(teshi_agent::backend::ToolActivityInfo {
            kind: Some("read".into()),
            input: Some(serde_json::json!({
                "path": abs_file.to_string_lossy().to_string()
            })),
            locations: vec![abs_file.to_string_lossy().to_string()],
        });

        // Collapsed single search: warm WARNING summary, no redundant `Done ` prefix.
        let mut collapsed = Vec::new();
        push_activity_group(&mut collapsed, &[&search], 80, false, false, Some(root));
        assert_eq!(collapsed.len(), 1);
        let collapsed_text = row_texts(&collapsed).join("\n");
        assert!(collapsed_text.contains("▸ Searched for fn push_railed"));
        assert!(!collapsed_text.contains("Done "));
        assert!(
            collapsed[0]
                .spans
                .iter()
                .any(|span| span.content.contains("Searched for")
                    && span.style.fg == Some(theme::WARNING)),
            "tool summary should use WARNING accent: {:?}",
            collapsed[0].spans
        );

        // Expanded single search: inner guide + tool name + structured pattern field, no duplicate header.
        let mut expanded = Vec::new();
        push_activity_group(&mut expanded, &[&search], 80, true, false, Some(root));
        let expanded_rows = row_texts(&expanded);
        assert!(expanded_rows[0].starts_with("▎ ▾ Searched for "));
        assert!(
            expanded_rows[1..].iter().all(|row| row.starts_with("▎ │ ")),
            "expanded rows must carry inner guide: {expanded_rows:?}"
        );
        assert!(
            expanded_rows[1].contains("✓ grep"),
            "tool badge should appear cleanly on row 1: {expanded_rows:?}"
        );
        assert!(
            expanded_rows
                .iter()
                .any(|row| row.contains("pattern: fn push_railed")),
            "structured pattern field should render cleanly: {expanded_rows:?}"
        );
        assert_eq!(
            expanded_rows
                .iter()
                .filter(|row| row.contains("Searched for"))
                .count(),
            1,
            "expanded single tool must not duplicate the summary line: {expanded_rows:?}"
        );
        assert!(
            !expanded_rows.iter().any(|row| row.contains("Done")),
            "expanded single tool must not repeat Done: {expanded_rows:?}"
        );

        // Collapsed single read at narrow width: relative path + middle-cut preserves `chat.rs`.
        let mut narrow_read = Vec::new();
        push_activity_group(&mut narrow_read, &[&read], 32, false, false, Some(root));
        let narrow_text = row_texts(&narrow_read).join("\n");
        assert!(
            narrow_text.contains("chat.rs"),
            "middle-cut path must keep filename visible: {narrow_text}"
        );
        assert!(
            !narrow_text.contains(&root.to_string_lossy().to_string()),
            "workspace root prefix should be relativized: {narrow_text}"
        );

        // Consecutive folded thoughts and tool groups stack tightly without blank rows,
        // while expanding one adds a trailing rail-carried separator row.
        let mut thought_a = message(AiRole::Assistant, "", Some("acp_reasoning"));
        thought_a.reasoning_content = Some("First reasoning step with `inline_code`.".into());
        let mut thought_b = message(AiRole::Assistant, "", Some("acp_reasoning"));
        thought_b.reasoning_content = Some("Second reasoning step.".into());

        app.agents[0].messages_mut().extend([
            message(AiRole::User, "Check pipeline", None),
            thought_a,
            read,
            thought_b,
            search,
            message(AiRole::Assistant, "All checked.", None),
        ]);
        app.agents[0].chat.turns.insert(0, true);

        let compact_rows = row_texts(&build_chat_lines(&app, 96, 40, ChatPlacement::Tab));
        let idx_t1 = compact_rows
            .iter()
            .position(|row| row.contains("First reasoning step"))
            .expect("first thought");
        let idx_r1 = compact_rows
            .iter()
            .position(|row| row.contains("Read crates/teshi-tui/src/ui/chat.rs"))
            .expect("relative read row");
        let idx_t2 = compact_rows
            .iter()
            .position(|row| row.contains("Second reasoning step"))
            .expect("second thought");
        let idx_s1 = compact_rows
            .iter()
            .position(|row| row.contains("Searched for fn push_railed"))
            .expect("search row");
        assert_eq!(
            idx_r1,
            idx_t1 + 1,
            "folded rows stack tightly: {compact_rows:?}"
        );
        assert_eq!(
            idx_t2,
            idx_r1 + 1,
            "folded rows stack tightly: {compact_rows:?}"
        );
        assert_eq!(
            idx_s1,
            idx_t2 + 1,
            "folded rows stack tightly: {compact_rows:?}"
        );

        // Expanding thought 1 adds an inner-guided body and a breathing gap before `read`.
        app.agents[0].chat.thoughts.insert(1, true);
        let open_rows = row_texts(&build_chat_lines(&app, 96, 40, ChatPlacement::Tab));
        let open_hdr = open_rows
            .iter()
            .position(|row| row.starts_with("▎ ▾ Thought"))
            .expect("expanded thought header");
        assert!(
            open_rows[open_hdr + 1].starts_with("▎ │ "),
            "expanded thought body uses inner guide: {open_rows:?}"
        );
        let open_r1 = open_rows
            .iter()
            .position(|row| row.contains("Read crates/teshi-tui/src/ui/chat.rs"))
            .expect("read row after expanded thought");
        assert_eq!(
            open_rows[open_r1 - 1],
            QUIET_RAIL,
            "expanded thought ends with a rail-carried breathing gap: {open_rows:?}"
        );
    }

    #[test]
    fn fold_header_hover_and_inner_guide_click_toggle_blocks() {
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        let mut thought = message(AiRole::Assistant, "", Some("acp_reasoning"));
        thought.reasoning_content = Some("Line one of thought\nLine two of thought".into());
        app.agents[0].messages_mut().extend([
            message(AiRole::User, "Inspect", None),
            thought,
            message(AiRole::Assistant, "Done.", None),
        ]);
        app.agents[0].chat.turns.insert(0, true);
        app.agents[0].chat.thoughts.insert(1, true);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
            .unwrap();
        let body = app.chat_history_rect.expect("chat history rect");
        let buf = terminal.backend().buffer();
        let header_y = (body.y..body.bottom())
            .find(|&y| {
                let row: String = (body.x..body.right())
                    .map(|x| buf[(x, y)].symbol())
                    .collect();
                row.contains("▾ Thought")
            })
            .expect("expanded thought header row");
        let body_y = header_y + 1;

        // Hovering the inner guide on a body row lights up the guide in PRIMARY and tints the header.
        let guide_x = body.x + QUIET_RAIL.width() as u16;
        app.mouse_position = Some((guide_x, body_y));
        terminal
            .draw(|f| render_chat_panel(f, &mut app, f.area(), true, ChatPlacement::Tab))
            .unwrap();
        let buf = terminal.backend().buffer();
        assert_eq!(
            buf[(guide_x, body_y)].fg,
            theme::PRIMARY,
            "hovering inner guide must highlight it in PRIMARY"
        );
        assert_eq!(
            buf[(guide_x, header_y)].bg,
            theme::HOVER_BG,
            "hovering inner guide must highlight its fold header with HOVER_BG"
        );

        // Clicking the inner guide column collapses the thought; body text stays outside that hitbox.
        let guide_hit = app.clickable_regions.iter().find(|region| {
            matches!(
                region,
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiToggleThought(1),
                    ..
                } if rect.y == body_y && rect.x == guide_x && rect.width == 2
            )
        });
        assert!(
            guide_hit.is_some(),
            "expanded thought body must expose a 2-cell inner-guide toggle hitbox"
        );

        // Body text to the right of the inner guide remains selectable and copies without rail chrome.
        let text_x = guide_x + INNER_GUIDE.width() as u16;
        let anchor_start = chat_anchor_at(&app, text_x, body_y)
            .expect("thought body text to the right of the inner guide must stay selectable");
        let anchor_end = chat_anchor_at(&app, text_x + "Line one of thought".len() as u16, body_y)
            .expect("thought body end anchor must resolve");
        app.chat_selection = Some(ChatSelection {
            agent_id: app.selected_agent,
            anchor: anchor_start,
            focus: anchor_end,
        });
        assert_eq!(
            selected_chat_text(&app).as_deref(),
            Some("Line one of thought")
        );

        // Triggering the inner guide action folds the thought back to its one-line preview.
        app.handle_action(crate::keymap::Action::AiToggleThought(1))
            .unwrap();
        assert!(
            !app.agents[0]
                .chat
                .thoughts
                .get(&1)
                .copied()
                .unwrap_or(false)
        );

        // Verify folded/expanded rendering stays within column bounds at 80, 96, 120, and 160 cols.
        for width in [80usize, 96, 120, 160] {
            let rows = build_chat_lines(&app, width, 30, ChatPlacement::Tab);
            assert!(
                rows.iter().all(|row| row.width() <= width),
                "folded transcript must fit within {width} columns"
            );
        }
    }

    #[test]
    fn test_image_box_keeps_aspect_within_width_and_row_cap() {
        let font = (10, 20);
        let cases = [
            // A 16:9 screenshot reaches the row cap before the body width.
            ((1920, 1080), 100, (57, 16)),
            // A narrow body caps the width instead.
            ((1920, 1080), 40, (40, 12)),
            // A tall image is capped by rows, not stretched.
            ((400, 2000), 100, (7, 16)),
            // A small image keeps its native size.
            ((50, 40), 100, (5, 2)),
            ((0, 40), 100, (0, 0)),
        ];
        for (pixels, max_cols, expected) in cases {
            assert_eq!(
                image_box(pixels, font, max_cols),
                expected,
                "{pixels:?} in {max_cols} cols"
            );
        }
    }

    #[test]
    fn test_input_rows_preserve_empty_lines_and_wide_character_cursor() {
        let (rows, cursor) = input_rows("hello\n\n", 7, 10);
        assert_eq!(rows.len(), 3);
        assert_eq!(cursor, (2, 0));
        assert_eq!(visual_line_count_for_width("hello\n", 10), 2);
        let (rows, cursor) = input_rows("ab你c", 2, 3);
        assert_eq!(
            rows.iter().map(ToString::to_string).collect::<Vec<_>>(),
            vec!["ab", "你c", ""]
        );
        assert_eq!(cursor, (1, 0));
        assert_eq!(input_rows("a\tb", 3, 8).1, (0, 5));
    }

    #[test]
    fn test_visual_cursor_pos_wraps_and_counts_lines() {
        assert_eq!(visual_cursor_pos("abcdef", 6, 4), (1, 2));
        assert_eq!(visual_cursor_pos("ab\ncd", 4, 10), (1, 1));
        assert_eq!(visual_cursor_pos("anything", 3, 0), (0, 0));
    }

    #[test]
    fn sidebar_focus_contrast_shows_distinct_title_marker_and_card_indicator() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_sidebar_visible = true;
        app.ai_sidebar_collapsed = false;
        app.ai_sidebar_focused = false;
        app.ai_input_focused = false;

        let mut terminal = Terminal::new(TestBackend::new(120, 26)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let sidebar = app.ai_sidebar_rect.expect("sidebar rect");
        let sidebar_header = |buf: &ratatui::buffer::Buffer| -> String {
            (0..sidebar.y)
                .map(|y| {
                    (0..sidebar.right().saturating_add(2))
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let unfocused_header = sidebar_header(terminal.backend().buffer());
        assert!(
            !unfocused_header.contains("● "),
            "unfocused sidebar header should not show active dot: {unfocused_header}"
        );
        let selected_card = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AgentSelect(index),
                    ..
                } if *index == app.selected_agent => Some(*rect),
                _ => None,
            })
            .expect("selected sidebar card");
        for y in [selected_card.y, selected_card.y + 1] {
            let rail = &terminal.backend().buffer()[(selected_card.x, y)];
            assert_eq!(
                (rail.symbol(), rail.fg),
                ("▌", theme::PRIMARY),
                "unfocused selected card keeps the bright rail on both rows so the open session stays scannable"
            );
        }
        assert_eq!(
            terminal.backend().buffer()[(selected_card.x + 1, selected_card.y)].bg,
            theme::SIDEBAR_ACTIVE_BG
        );

        app.ai_sidebar_focused = true;
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let focused_header = sidebar_header(terminal.backend().buffer());
        assert!(
            focused_header.contains("● "),
            "focused sidebar header should show active dot: {focused_header}"
        );
        let rail = &terminal.backend().buffer()[(selected_card.x, selected_card.y)];
        assert_eq!(
            (rail.symbol(), rail.fg),
            ("▌", theme::PRIMARY),
            "focused selected card should use the bright rail"
        );
        assert_eq!(
            terminal.backend().buffer()[(selected_card.x + 1, selected_card.y)].bg,
            theme::SIDEBAR_FOCUSED_BG
        );
    }

    #[test]
    fn acp_plan_card_and_dynamic_slash_suggestions_render() {
        use teshi_agent::backend::{AgentBackendKind, AgentBackendStatus};
        use teshi_agent_runtime::backend::{AcpBackendConfig, AgentBackendRuntime};

        let (mut app, project, _store) = activity_test_app();
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../teshi-agent-runtime/tests/fixtures/fake_acp_agent.py");
        let config = AcpBackendConfig::new(teshi_acp::AcpAgentCommand {
            program: if cfg!(windows) { "python" } else { "python3" }.into(),
            args: vec![
                script.to_string_lossy().into_owned(),
                "commands_and_plan".into(),
            ],
            cwd: project.path().into(),
            env: Default::default(),
        });
        app.agents[0].backend = AgentBackendRuntime::new(AgentBackendKind::Acp, 2);
        app.agents[0].backend.configure_acp(config).unwrap();
        app.agents[0].backend.start().unwrap();
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0]
            .backend
            .submit_turn(
                None,
                vec![teshi_core::llm::ChatMessage::text("user", "plan please")],
                None,
            )
            .unwrap();
        poll_activity_until(&mut app, |app| {
            app.agent().backend.status() != AgentBackendStatus::Running
        });
        app.poll_llm_events();

        let rows = row_texts(&build_chat_lines(&app, 100, 60, ChatPlacement::Tab));
        assert!(rows.iter().any(|r| r.contains("Plan")), "{rows:?}");
        assert!(
            rows.iter()
                .any(|r| r.contains("✓") && r.contains("Read feature files")),
            "{rows:?}"
        );
        assert!(
            rows.iter()
                .any(|r| r.contains("◐") && r.contains("Verify scenario steps")),
            "{rows:?}"
        );

        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = true;
        app.slash_suggestion_active = true;
        app.agent_mut().input.set_text("/rev".into());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("/review"), "{screen}");
        assert!(screen.contains("(path)"), "{screen}");

        app.agents[0].backend.start().unwrap();
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0]
            .backend
            .submit_turn(
                None,
                vec![teshi_core::llm::ChatMessage::text("user", "done")],
                None,
            )
            .unwrap();
        poll_activity_until(&mut app, |app| {
            app.agent().backend.status() != AgentBackendStatus::Running
        });
        app.poll_llm_events();

        let rows_after = row_texts(&build_chat_lines(&app, 100, 60, ChatPlacement::Tab));
        assert!(
            !rows_after
                .iter()
                .any(|r| r.contains("✓") && r.contains("Read feature files")),
            "plan_removed must clear rendered plan card: {rows_after:?}"
        );
    }

    #[test]
    fn ai_sidebar_hover_inline_settle_button_tracks_next_card_after_settle() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        // `a` reuses a blank draft; seed each card before starting the next.
        app.agents[0].title = "Session A".into();
        app.agents[0].input.set_text("draft".to_string());
        app.handle_action(crate::keymap::Action::AgentNew).unwrap();
        app.agents[1].title = "Session B".into();
        app.agents[1].input.set_text("draft".to_string());
        app.handle_action(crate::keymap::Action::AgentNew).unwrap();
        app.agents[2].title = "Session C".into();
        app.selected_agent = 0;

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        let draw_frame = |terminal: &mut Terminal<TestBackend>, app: &mut App| {
            terminal
                .draw(|frame| crate::ui::render(frame, app))
                .unwrap();
        };

        draw_frame(&mut terminal, &mut app);
        let id_b = app.agents[1].id;
        let id_c = app.agents[2].id;
        // Active list orders newest-first: C (top), B (middle), A (bottom).
        let hit_c = app
            .ai_sidebar_hit_cache
            .items
            .iter()
            .find(|item| item.settle_agent_id == Some(id_c))
            .cloned()
            .expect("active session C has a hit area");
        let btn_c = hit_c
            .archive_btn_rect
            .expect("wide sidebar allocates inline settle button");
        assert_eq!(hit_c.row_rect.height, 2);

        // Default state without pointer motion: no inline settle button drawn.
        let default_row: String = (hit_c.row_rect.x..hit_c.row_rect.right())
            .map(|x| terminal.backend().buffer()[(x, hit_c.row_rect.y)].symbol())
            .collect();
        assert!(!default_row.contains('✓'), "{default_row}");

        // 1. Row hover (outside button): reveals secondary-styled inline settle pill.
        app.handle_mouse_event(
            MouseEventKind::Moved,
            hit_c.row_rect.x + 1,
            hit_c.row_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(
            app.ai_sidebar_hover.hovered_card_key.as_deref(),
            Some(hit_c.card_key.as_str())
        );
        assert!(!app.ai_sidebar_hover.hovering_archive_btn);
        draw_frame(&mut terminal, &mut app);
        let row_hovered: String = (hit_c.row_rect.x..hit_c.row_rect.right())
            .map(|x| terminal.backend().buffer()[(x, hit_c.row_rect.y)].symbol())
            .collect();
        assert!(row_hovered.contains('✓'), "{row_hovered}");
        assert_eq!(
            terminal.backend().buffer()[(btn_c.x + 1, btn_c.y)].bg,
            theme::ACTION_CHIP_PRIMARY_BG
        );

        // 2. Button hover: highlights pill in primary purple with white text.
        app.handle_mouse_event(
            MouseEventKind::Moved,
            btn_c.x + 1,
            btn_c.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(app.ai_sidebar_hover.hovering_archive_btn);
        draw_frame(&mut terminal, &mut app);
        assert_eq!(
            terminal.backend().buffer()[(btn_c.x + 1, btn_c.y)].bg,
            theme::PRIMARY
        );
        assert_eq!(
            terminal.backend().buffer()[(btn_c.x + 1, btn_c.y)].fg,
            theme::FG
        );

        // 3. Clicking the inline button settles C without switching away from A.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            btn_c.x + 1,
            btn_c.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(app.agents[2].settled, "session C is settled");
        assert_eq!(
            app.selected_agent, 0,
            "settling inactive session C must keep session A active"
        );

        // 4. On the very next redraw, session B slides up under the stationary
        //    cursor and immediately gets the highlighted hover settle button
        //    without requiring extra mouse movement.
        draw_frame(&mut terminal, &mut app);
        let expected_b_key = format!("agent:{id_b}");
        assert_eq!(
            app.ai_sidebar_hover.hovered_card_key.as_deref(),
            Some(expected_b_key.as_str()),
            "card sliding under the stationary cursor immediately inherits hover"
        );
        assert!(app.ai_sidebar_hover.hovering_archive_btn);
        assert_eq!(
            terminal.backend().buffer()[(btn_c.x + 1, btn_c.y)].bg,
            theme::PRIMARY
        );
        // Clicking again at the same spot settles session B seamlessly.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            btn_c.x + 1,
            btn_c.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(app.agents[1].settled, "session B is settled on next click");
        assert_eq!(app.selected_agent, 0);

        // 5. Keyboard navigation suppresses residual hover until pointer moves again.
        let hit_a = app
            .ai_sidebar_hit_cache
            .items
            .iter()
            .find(|item| item.settle_agent_id == Some(app.agents[0].id))
            .cloned()
            .expect("session A hit area");
        app.handle_mouse_event(
            MouseEventKind::Moved,
            hit_a.row_rect.x + 1,
            hit_a.row_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(app.ai_sidebar_hover.hovered_card_key.is_some());
        app.handle_action(crate::keymap::Action::AgentNext).unwrap();
        draw_frame(&mut terminal, &mut app);
        assert!(
            app.ai_sidebar_hover.hovered_card_key.is_none(),
            "keyboard navigation suppresses hover even on redraw until pointer moves"
        );
    }

    #[test]
    fn composer_dir_badge_shows_standalone_path_and_ellipsizes_when_narrow() {
        let (mut app, project, _store) = activity_test_app();
        let dir = project.path().join("projects").join("standalone-project");
        app.agent_mut().member_dir = Some(dir.clone());

        let full = composer_dir_badge_text(&app, u16::MAX).expect("directory badge");
        assert_eq!(full.trim(), dir.to_string_lossy());

        let narrow = composer_dir_badge_text(&app, 25).expect("narrow directory badge");
        let narrow = narrow.trim();
        assert!(narrow.width() <= 25, "{narrow}");
        assert!(narrow.contains('…'), "{narrow}");
        assert!(narrow.ends_with("project"), "{narrow}");
        assert_eq!(composer_dir_badge_text(&app, 0), None);
    }

    #[test]
    fn composer_dir_badge_includes_directory_for_unassigned_conversations() {
        let previous = crate::i18n::effective_locale();
        let (mut app, project, _store) = activity_test_app();
        app.agents[0].unassigned_dir = true;
        app.agents[0].member_dir = None;
        let dir_name = project.path().to_string_lossy();

        for locale in [
            teshi_engine::EffectiveUiLocale::En,
            teshi_engine::EffectiveUiLocale::ZhCn,
        ] {
            crate::i18n::set_effective_locale(locale);
            let unspecified = crate::i18n::t("workspace.sidebar.unspecified");
            let badge = composer_dir_badge_text(&app, u16::MAX).expect("badge should render");
            assert_eq!(badge, format!(" {unspecified} · {dir_name} "));

            // When the width is too tight for both label and directory, keep
            // the unspecified tag without a trailing separator.
            let tight = composer_dir_badge_text(&app, unspecified.width() as u16 + 2)
                .expect("tight badge should render");
            assert_eq!(tight, format!(" {unspecified} "));
        }
        crate::i18n::set_effective_locale(previous);
    }

    #[test]
    fn composer_toolbar_preserves_status_with_long_directory_path() {
        let (mut app, _project, _store) = activity_test_app();
        app.agent_mut().member_dir = Some(std::path::PathBuf::from(
            r"C:\Users\user\AppData\Local\Temp\tmp-workspace-0123456\project",
        ));

        // 62-col toolbar (64-col terminal): must keep >= 32 cols for ACP controls
        // so status chips (`Error ▾`, `Not connected ▾`) do not collapse to `⋯`.
        let compact_area = Rect::new(0, 0, 62, 1);
        let (_, compact_dir_width) =
            composer_dir_badge_for_area(&app, compact_area).expect("compact badge");
        let compact_controls_width = compact_area.width.saturating_sub(compact_dir_width + 1);
        assert!(
            compact_controls_width >= 32,
            "expected >= 32 cols for ACP controls, got {compact_controls_width}"
        );

        // 101-col toolbar (150-col terminal with sidebar): connected native controls
        // must still render `Ready` alongside the long directory path.
        app.agent_mut().backend_selected = true;
        app.agent_mut().daemon_session_id = Some("test-session".into());
        app.agent_mut().mirrored_connected = true;
        app.agent_mut().status = AiStatus::Idle;
        app.active_model_label = Some("Fixture (fixture)".into());
        let wide_area = Rect::new(0, 0, 101, 1);
        let backend = ratatui::backend::TestBackend::new(wide_area.width, 1);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| render_chat_toolbar(frame, &mut app, wide_area))
            .unwrap();
        let row: String = (0..wide_area.width)
            .map(|x| terminal.backend().buffer()[(x, 0)].symbol())
            .collect();
        assert!(row.contains("Ready"), "expected `Ready` in toolbar: {row}");
        assert!(
            row.contains("project"),
            "expected directory suffix in toolbar: {row}"
        );
    }

    #[test]
    fn composer_button_width_fits_the_widest_label_and_steps_down_when_narrow() {
        let widest = [
            crate::i18n::t("chat.composer.send"),
            crate::i18n::t("chat.composer.queue"),
            crate::i18n::t("chat.composer.stop"),
        ]
        .into_iter()
        .map(|label| label.width() as u16)
        .max()
        .unwrap_or(0);
        let widest_compact = [
            crate::i18n::t("chat.composer.send.compact"),
            crate::i18n::t("chat.composer.queue.compact"),
            crate::i18n::t("chat.composer.stop.compact"),
        ]
        .into_iter()
        .map(|label| label.width() as u16)
        .max()
        .unwrap_or(0);
        assert!(widest > 0);
        assert_eq!(composer_button_width(13), 0);
        assert_eq!(composer_button_width(25), widest_compact);
        assert_eq!(composer_button_width(widest + 17), widest);
    }

    #[test]
    fn streaming_keeps_scrolled_viewport_fixed_and_jump_pill_returns_to_bottom() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        let history = (0..40)
            .map(|i| format!("history-row-{i:02}"))
            .collect::<Vec<_>>()
            .join("\n");
        app.agents[0]
            .messages_mut()
            .push(message(AiRole::Assistant, &history, None));
        app.agents[0].status = AiStatus::Waiting;
        *app.agents[0].partial_response_mut() = "stream-line-00\nstream-line-01".to_string();

        let mut terminal = Terminal::new(TestBackend::new(90, 28)).unwrap();
        let draw = |terminal: &mut Terminal<TestBackend>, app: &mut crate::app::App| {
            app.clickable_regions.clear();
            terminal
                .draw(|frame| render_chat_panel(frame, app, frame.area(), true, ChatPlacement::Tab))
                .unwrap();
        };

        // Initially pinned at bottom: no jump pill.
        draw(&mut terminal, &mut app);
        let body = app.chat_history_rect.expect("chat history rect");
        assert_eq!(app.agent().scroll_offset, 0);
        assert_eq!(app.agent().scroll_anchor_top, None);
        assert!(
            !app.clickable_regions.iter().any(|r| matches!(
                r,
                ClickableRegion::ActionButton {
                    action: crate::keymap::Action::AiScrollBottom,
                    ..
                }
            )),
            "jump pill must stay hidden when pinned at bottom"
        );

        // User scrolls up via mouse wheel to read earlier messages.
        for _ in 0..3 {
            app.handle_mouse_event(
                MouseEventKind::ScrollUp,
                body.x + 2,
                body.y + 2,
                KeyModifiers::NONE,
            )
            .unwrap();
        }
        draw(&mut terminal, &mut app);
        let anchored_top = app
            .agent()
            .scroll_anchor_top
            .expect("scrolling up latches a top-row anchor");
        let snapshot_rows = |terminal: &Terminal<TestBackend>, body: Rect| -> Vec<String> {
            let buf = terminal.backend().buffer();
            (0..5.min(body.height))
                .map(|dy| {
                    (body.x..body.right())
                        .map(|x| buf[(x, body.y + dy)].symbol())
                        .collect::<String>()
                })
                .collect()
        };
        let rows_before_stream = snapshot_rows(&terminal, body);
        let offset_before_stream = app.agent().scroll_offset;
        assert!(offset_before_stream > 0);

        // Agent keeps streaming new lines while the user stays scrolled up.
        for step in 2..20 {
            app.agents[0]
                .partial_response_mut()
                .push_str(&format!("\nstream-line-{step:02}"));
            draw(&mut terminal, &mut app);
            assert_eq!(
                app.agent().scroll_anchor_top,
                Some(anchored_top),
                "top anchor must stay fixed at step {step}"
            );
            assert_eq!(
                snapshot_rows(&terminal, body),
                rows_before_stream,
                "visible rows must not drift or jitter while streaming at step {step}"
            );
        }
        assert!(
            app.agent().scroll_offset > offset_before_stream,
            "scroll_offset tracks distance from the newly grown bottom"
        );

        // Bottom-center jump pill is rendered and centered within body.
        let pill_rect = app
            .clickable_regions
            .iter()
            .rev()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiScrollBottom,
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("jump-to-bottom pill should render while scrolled up");
        assert_eq!(pill_rect.y, body.bottom().saturating_sub(1));
        let expected_x = body.x + body.width.saturating_sub(pill_rect.width) / 2;
        assert_eq!(
            pill_rect.x, expected_x,
            "pill should be centered horizontally"
        );
        let pill_text: String = (pill_rect.x..pill_rect.right())
            .map(|x| terminal.backend().buffer()[(x, pill_rect.y)].symbol())
            .collect();
        assert_eq!(pill_text, crate::i18n::t("chat.scroll.jump_streaming"));

        // Hovering the pill highlights it.
        app.handle_mouse_event(
            MouseEventKind::Moved,
            pill_rect.x + 1,
            pill_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        draw(&mut terminal, &mut app);
        assert_eq!(
            terminal.backend().buffer()[(pill_rect.x + 1, pill_rect.y)].bg,
            theme::PRIMARY
        );

        // Clicking the pill jumps straight to the bottom without starting selection.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            pill_rect.x + 1,
            pill_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(app.agent().scroll_offset, 0);
        assert_eq!(app.agent().scroll_anchor_top, None);
        assert!(
            app.chat_selection.is_none(),
            "clicking the jump pill must not start text selection"
        );

        // Next render shows latest streamed lines and hides the jump pill.
        draw(&mut terminal, &mut app);
        assert!(
            !app.clickable_regions.iter().any(|r| matches!(
                r,
                ClickableRegion::ActionButton {
                    action: crate::keymap::Action::AiScrollBottom,
                    ..
                }
            )),
            "jump pill disappears once back at the bottom"
        );
        let screen: String = (body.y..body.bottom())
            .map(|y| {
                (body.x..body.right())
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            screen.contains("stream-line-19"),
            "jumping to bottom must reveal latest output, got:\n{screen}"
        );

        // Auto-follow resumes for subsequent streamed lines.
        app.agents[0]
            .partial_response_mut()
            .push_str("\nstream-line-20");
        draw(&mut terminal, &mut app);
        assert_eq!(app.agent().scroll_offset, 0);
        assert_eq!(app.agent().scroll_anchor_top, None);
        let screen_after: String = (body.y..body.bottom())
            .map(|y| {
                (body.x..body.right())
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            screen_after.contains("stream-line-20"),
            "auto-follow must resume after jumping to bottom, got:\n{screen_after}"
        );
    }

    #[test]
    fn busy_composer_shows_stop_button_and_cancelled_turn_renders_clickable_continue() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agents[0].status = AiStatus::Waiting;
        *app.agents[0].partial_response_mut() = "Halfway answer".to_string();

        let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
        let draw = |terminal: &mut Terminal<TestBackend>, app: &mut crate::app::App| {
            app.clickable_regions.clear();
            terminal
                .draw(|frame| render_chat_panel(frame, app, frame.area(), true, ChatPlacement::Tab))
                .unwrap();
        };

        // 1. Busy with empty composer shows Stop button (not Queue).
        draw(&mut terminal, &mut app);
        let stop_rect = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiCancel,
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("busy empty composer must expose Stop button");
        let stop_text: String = (stop_rect.x..stop_rect.right())
            .map(|x| terminal.backend().buffer()[(x, stop_rect.y)].symbol())
            .collect();
        assert_eq!(stop_text, crate::i18n::t("chat.composer.stop"));

        // 2. Clicking Stop cancels the turn without adding `[cancelled]`.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            stop_rect.x + 1,
            stop_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(app.agent().status, AiStatus::Idle);
        assert!(app.agent().turn_cancelled());
        assert!(
            !app.agent()
                .messages()
                .iter()
                .any(|m| m.content.contains("[cancelled"))
        );

        // 3. Transcript shows partial reply + clickable Continue button, never `[cancelled]`.
        draw(&mut terminal, &mut app);
        let buf = terminal.backend().buffer();
        let screen: String = (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("Halfway answer"), "{screen}");
        assert!(!screen.contains("[cancelled"), "{screen}");
        let continue_rect = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiContinueTask,
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("cancelled turn must render clickable Continue button");
        let continue_text: String = (continue_rect.x..continue_rect.right())
            .map(|x| terminal.backend().buffer()[(x, continue_rect.y)].symbol())
            .collect();
        assert_eq!(continue_text, crate::i18n::t("chat.continue_button"));

        // 4. Clicking Continue dispatches continuation and does not start text selection.
        app.agent_mut().input.set_text("keep draft".to_string());
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            continue_rect.x + 1,
            continue_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(!app.agent().turn_cancelled());
        assert!(
            app.chat_selection.is_none(),
            "clicking inline Continue must not start text selection"
        );
        assert_eq!(
            app.agent().input.text(),
            "keep draft",
            "continuing must not overwrite composer draft"
        );
    }

    #[test]
    fn sidebar_distinguishes_awaiting_approval_from_running_and_sorts_it_first() {
        use ratatui::{Terminal, backend::TestBackend};
        use std::time::{Duration, Instant};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agents[0].title = "Idle chat".to_string();

        let mut running = crate::app::AgentThread::new_with_backend(
            1,
            "Still running",
            teshi_agent::backend::AgentBackendKind::Native,
        );
        running.status = AiStatus::Waiting;
        running.task_started = Some(Instant::now() - Duration::from_secs(30));

        let mut awaiting = crate::app::AgentThread::new_with_backend(
            2,
            "Needs confirm",
            teshi_agent::backend::AgentBackendKind::Acp,
        );
        awaiting.status = AiStatus::AwaitingApproval;
        awaiting.task_started = Some(Instant::now() - Duration::from_secs(5));
        app.agents.push(running);
        app.agents.push(awaiting);

        let sections = app.agent_sidebar_sections();
        assert_eq!(
            sections.working,
            vec![2, 1],
            "awaiting-approval chats should sort ahead of running chats in the Working shelf"
        );

        let mut terminal = Terminal::new(TestBackend::new(34, 24)).unwrap();
        terminal
            .draw(|frame| {
                crate::ui::pointer_controls::render_agent_sidebar(frame, &mut app, frame.area())
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let rows: Vec<String> = (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect();
        let screen = rows.join("\n");
        let approval_badge = crate::i18n::t("chat.sidebar.awaiting_approval");
        let awaiting_row = rows
            .iter()
            .position(|row| row.contains("Needs confirm"))
            .expect("awaiting-approval card renders");
        let running_row = rows
            .iter()
            .position(|row| row.contains("Still running"))
            .expect("running card renders");
        assert!(
            awaiting_row < running_row,
            "awaiting card should render above running card:\n{screen}"
        );
        assert!(
            rows[awaiting_row].contains(approval_badge),
            "awaiting card should show `{approval_badge}` instead of Working:\n{screen}"
        );
        assert!(
            !rows[awaiting_row].contains(crate::i18n::t("chat.sidebar.working")),
            "awaiting card must not show Working:\n{screen}"
        );
        assert!(
            screen.contains("· ◆ 1"),
            "Working shelf header should surface awaiting approval count:\n{screen}"
        );
        let badge_col = (0..buf.area.width)
            .find(|&x| buf[(x, awaiting_row as u16)].symbol() == "◆")
            .expect("approval diamond glyph");
        assert_eq!(
            buf[(badge_col, awaiting_row as u16)].fg,
            theme::ACCENT,
            "approval indicator should use accent highlight"
        );
    }

    #[test]
    fn tab_cycles_ai_focus_across_transcript_input_and_composer_button() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = false;
        app.ai_composer_button_focused = false;
        app.ai_sidebar_focused = false;

        // Transcript -> Composer Input
        app.handle_action(crate::keymap::Action::AiFocusCycleNext)
            .unwrap();
        assert!(app.ai_input_focused);
        assert!(!app.ai_composer_button_focused);
        assert!(
            app.agent().attached_contexts.is_empty(),
            "Tab must not silently attach a context capsule bar"
        );

        // Composer Input -> Composer Button (Send / Stop)
        app.handle_action(crate::keymap::Action::AiFocusCycleNext)
            .unwrap();
        assert!(!app.ai_input_focused);
        assert!(app.ai_composer_button_focused);

        // Focused composer button highlights visually in the rendered frame.
        app.agents[0].status = AiStatus::Waiting;
        let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
        app.clickable_regions.clear();
        terminal
            .draw(|frame| {
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab)
            })
            .unwrap();
        let stop_rect = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiCancel,
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("busy composer button renders");
        assert_eq!(
            terminal.backend().buffer()[(stop_rect.x + 1, stop_rect.y)].bg,
            theme::ERROR,
            "focused Stop button should highlight with active fill"
        );

        // Activating the focused Stop button cancels the running turn.
        app.handle_action(crate::keymap::Action::AiComposerButtonActivate)
            .unwrap();
        assert_eq!(app.agent().status, AiStatus::Idle);
        assert!(app.agent().turn_cancelled());
        assert!(!app.ai_composer_button_focused);

        // Backward cycle: Transcript -> Composer Button -> Composer Input -> Transcript.
        app.handle_action(crate::keymap::Action::AiFocusCyclePrev)
            .unwrap();
        assert!(app.ai_composer_button_focused);
        assert!(!app.ai_input_focused);
        app.handle_action(crate::keymap::Action::AiFocusCyclePrev)
            .unwrap();
        assert!(app.ai_input_focused);
        assert!(!app.ai_composer_button_focused);
        app.handle_action(crate::keymap::Action::AiFocusCyclePrev)
            .unwrap();
        assert!(!app.ai_input_focused);
        assert!(!app.ai_composer_button_focused);
    }

    #[test]
    fn double_clicking_sidebar_card_or_chat_header_renames_conversation_inline() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agents[0].title = "Agent 1".to_string();

        // 1. Double-click the sidebar card to start inline rename.
        let mut terminal = Terminal::new(TestBackend::new(110, 26)).unwrap();
        let draw_full = |terminal: &mut Terminal<TestBackend>, app: &mut crate::app::App| {
            terminal
                .draw(|frame| crate::ui::render(frame, app))
                .unwrap();
        };
        draw_full(&mut terminal, &mut app);
        let card_rect = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AgentSelect(0),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("sidebar card should be clickable");

        // Single click selects without opening rename.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            card_rect.x + 2,
            card_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(app.agent_title_rename.is_none());

        // Second click within double-click window opens inline sidebar rename.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            card_rect.x + 2,
            card_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(
            app.agent_title_rename.as_ref().map(|r| r.origin),
            Some(crate::app::AgentTitleRenameOrigin::Sidebar)
        );
        draw_full(&mut terminal, &mut app);
        assert!(
            app.agent_title_rename_rect.is_some(),
            "inline sidebar rename editor should record its rect"
        );

        // Clear with Ctrl+U, type a Chinese title, press Enter to save.
        assert!(app.handle_agent_title_rename_key(KeyEvent::new(
            KeyCode::Char('u'),
            KeyModifiers::CONTROL,
        )));
        for ch in "滚动修复会话".chars() {
            assert!(app.handle_agent_title_rename_key(KeyEvent::new(
                KeyCode::Char(ch),
                KeyModifiers::NONE,
            )));
        }
        assert!(
            app.handle_agent_title_rename_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE,))
        );
        assert!(app.agent_title_rename.is_none());
        assert_eq!(app.agent().title, "滚动修复会话");
        assert_eq!(app.agent().custom_title.as_deref(), Some("滚动修复会话"));

        // 2. Double-click the chat panel top title bar to rename again, and Esc cancels.
        draw_full(&mut terminal, &mut app);
        let header_rect = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ChatPanelTitle { rect } => Some(*rect),
                _ => None,
            })
            .expect("chat panel title should be clickable");
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            header_rect.x + 1,
            header_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(app.agent_title_rename.is_none());
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            header_rect.x + 1,
            header_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(
            app.agent_title_rename.as_ref().map(|r| r.origin),
            Some(crate::app::AgentTitleRenameOrigin::ChatTitle)
        );
        draw_full(&mut terminal, &mut app);
        assert!(app.agent_title_rename_rect.is_some());
        assert!(
            app.handle_agent_title_rename_key(KeyEvent::new(
                KeyCode::Char('!'),
                KeyModifiers::NONE,
            ))
        );
        assert!(
            app.handle_agent_title_rename_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE,))
        );
        assert!(app.agent_title_rename.is_none());
        assert_eq!(
            app.agent().title,
            "滚动修复会话",
            "Esc must discard inline title edits"
        );
    }

    #[test]
    fn sidebar_renders_five_card_cap_show_more_toggle_and_header_focus() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_sidebar_collapsed = false;
        app.ai_sidebar_visible = true;
        let now = std::time::SystemTime::now();
        app.agents[0].title = "Chat 1".into();
        app.agents[0].last_activity_at = now - std::time::Duration::from_secs(600);
        for i in 1..7 {
            let mut thread = crate::app::AgentThread::new(i, &format!("Chat {}", i + 1));
            thread.last_activity_at = now - std::time::Duration::from_secs(600 - (i as u64) * 10);
            app.agents.push(thread);
        }
        app.selected_agent = 6;
        app.ai_sidebar_focused = true;

        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let draw_frame = |terminal: &mut Terminal<TestBackend>, app: &mut App| {
            terminal
                .draw(|frame| crate::ui::render(frame, app))
                .unwrap();
        };
        draw_frame(&mut terminal, &mut app);
        let sidebar = app.ai_sidebar_rect.expect("sidebar rect");
        let sidebar_text = |buf: &ratatui::buffer::Buffer| -> String {
            (sidebar.y..sidebar.bottom())
                .map(|y| {
                    (sidebar.x..sidebar.right())
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };

        let text = sidebar_text(terminal.backend().buffer());
        assert!(text.contains("Chat 7"), "{text}");
        assert!(text.contains("Chat 5"), "{text}");
        assert!(
            !text.contains("Chat 4"),
            "4th card is hidden behind +4 more by default:\n{text}"
        );
        assert!(text.contains("+4 more"), "expected +4 more toggle:\n{text}");

        // Switching the configurable cap to 5 reveals 5 cards behind `+2 more`.
        app.set_ai_sidebar_group_limit(5);
        draw_frame(&mut terminal, &mut app);
        let text = sidebar_text(terminal.backend().buffer());
        assert!(text.contains("Chat 7"), "{text}");
        assert!(text.contains("Chat 3"), "{text}");
        assert!(
            !text.contains("Chat 2"),
            "6th card is hidden behind +2 more:\n{text}"
        );
        assert!(text.contains("+2 more"), "expected +2 more toggle:\n{text}");

        // Clicking `+2 more` reveals the 2 hidden cards and flips the row to
        // the count-less `Collapse` row (each reveal step uncovers at most 3
        // cards; one collapse later resets the group to 3 in a single step).
        let more_btn = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                crate::app::ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiSidebarRevealGroupMore { section, key },
                    ..
                } => Some((*rect, *section, key.clone())),
                _ => None,
            })
            .expect("show more clickable row");
        app.handle_action(crate::keymap::Action::AiSidebarRevealGroupMore {
            section: more_btn.1,
            key: more_btn.2,
        })
        .unwrap();
        assert!(more_btn.0.width > 0);
        draw_frame(&mut terminal, &mut app);
        let expanded_text = sidebar_text(terminal.backend().buffer());
        assert!(expanded_text.contains("Chat 1"), "{expanded_text}");
        assert!(expanded_text.contains("Collapse"), "{expanded_text}");
        assert!(
            !expanded_text.contains("Collapse 2"),
            "collapse row is count-less:\n{expanded_text}"
        );

        // Clicking `Collapse` resets the group to 3 visible cards in one step
        // and restores the `+4 more` row (7 shown - 3 visible = 4 hidden).
        let less_btn = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                crate::app::ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiSidebarCollapseGroupMore { section, key },
                    ..
                } => Some((*rect, *section, key.clone())),
                _ => None,
            })
            .expect("collapse clickable row");
        app.handle_action(crate::keymap::Action::AiSidebarCollapseGroupMore {
            section: less_btn.1,
            key: less_btn.2,
        })
        .unwrap();
        assert!(less_btn.0.width > 0);
        draw_frame(&mut terminal, &mut app);
        let collapsed_text = sidebar_text(terminal.backend().buffer());
        assert!(
            !collapsed_text.contains("Chat 1"),
            "revealed card is hidden again after collapse:\n{collapsed_text}"
        );
        assert!(collapsed_text.contains("+4 more"), "{collapsed_text}");

        // Climbing to the group header moves the highlight off the previous
        // conversation, which stays visible under the expanded header.
        app.handle_action(crate::keymap::Action::AiSidebarCollapse)
            .unwrap();
        draw_frame(&mut terminal, &mut app);
        let header_y = sidebar.y;
        let header_buf = terminal.backend().buffer();
        assert_eq!(header_buf[(sidebar.x, header_y)].symbol(), "▌");
        assert_eq!(header_buf[(sidebar.x, header_y)].fg, theme::PRIMARY);
        assert_eq!(
            header_buf[(sidebar.x, header_y)].bg,
            theme::SIDEBAR_FOCUSED_BG
        );
        assert_eq!(
            header_buf[(sidebar.x + 1, header_y)].fg,
            theme::PRIMARY,
            "focused group chevron should use the primary accent"
        );
        assert_eq!(
            header_buf[(sidebar.right() - 1, header_y)].bg,
            theme::SIDEBAR_FOCUSED_BG,
            "focused group highlight should span the full header row"
        );
        let conversation_rect = |app: &App| {
            app.clickable_regions
                .iter()
                .find_map(|region| match region {
                    crate::app::ClickableRegion::ActionButton {
                        rect,
                        action: crate::keymap::Action::AgentSelect(index),
                        ..
                    } if *index == app.selected_agent => Some(*rect),
                    _ => None,
                })
                .expect("conversation remains visible")
        };
        let previous_card = conversation_rect(&app);
        assert_eq!(previous_card.height, 2);
        for y in previous_card.y..previous_card.bottom() {
            assert_eq!(header_buf[(previous_card.x, y)].symbol(), " ");
            assert_eq!(header_buf[(previous_card.x, y)].bg, theme::SIDEBAR_BG);
        }

        app.handle_action(crate::keymap::Action::AiSidebarExpand)
            .unwrap();
        draw_frame(&mut terminal, &mut app);
        assert_eq!(app.selected_agent, 6);
        let card = conversation_rect(&app);
        let card_buf = terminal.backend().buffer();
        assert_eq!(card_buf[(card.x, card.y)].symbol(), "▌");
        assert_eq!(card_buf[(card.x, card.y)].bg, theme::SIDEBAR_FOCUSED_BG);
    }

    #[test]
    fn sidebar_collapse_row_resets_group_to_three_after_shrink() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_sidebar_collapsed = false;
        app.ai_sidebar_visible = true;
        let now = std::time::SystemTime::now();
        app.agents[0].title = "Chat 1".into();
        app.agents[0].last_activity_at = now - std::time::Duration::from_secs(600);
        for i in 1..9 {
            let mut thread = crate::app::AgentThread::new(i, &format!("Chat {}", i + 1));
            thread.last_activity_at = now - std::time::Duration::from_secs(600 - (i as u64) * 10);
            app.agents.push(thread);
        }
        app.selected_agent = 8;
        app.ai_sidebar_focused = true;

        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let draw_frame = |terminal: &mut Terminal<TestBackend>, app: &mut App| {
            terminal
                .draw(|frame| crate::ui::render(frame, app))
                .unwrap();
        };
        let sidebar = {
            draw_frame(&mut terminal, &mut app);
            app.ai_sidebar_rect.expect("sidebar rect")
        };
        let sidebar_text = |buf: &ratatui::buffer::Buffer| -> String {
            (sidebar.y..sidebar.bottom())
                .map(|y| {
                    (sidebar.x..sidebar.right())
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };

        // 9 cards capped at 3 start behind `+6 more`.
        let text = sidebar_text(terminal.backend().buffer());
        assert!(text.contains("+6 more"), "{text}");

        // Two reveal clicks expose all 9 cards; the overflow row becomes the
        // count-less `Collapse` row (a step never reveals more than 3).
        for expected in ["+3 more", "Collapse"] {
            let more_btn = app
                .clickable_regions
                .iter()
                .find_map(|region| match region {
                    crate::app::ClickableRegion::ActionButton {
                        rect,
                        action: crate::keymap::Action::AiSidebarRevealGroupMore { section, key },
                        ..
                    } => Some((*rect, *section, key.clone())),
                    _ => None,
                })
                .expect("show more clickable row");
            assert!(more_btn.0.width > 0);
            app.handle_action(crate::keymap::Action::AiSidebarRevealGroupMore {
                section: more_btn.1,
                key: more_btn.2,
            })
            .unwrap();
            draw_frame(&mut terminal, &mut app);
            let text = sidebar_text(terminal.backend().buffer());
            assert!(text.contains(expected), "expected {expected}:\n{text}");
        }
        assert!(
            !sidebar_text(terminal.backend().buffer()).contains("+6 more"),
            "reveal shrinks the overflow row"
        );

        // Settling the 3 oldest chats shrinks the Active group to 6 cards. The
        // collapse row must still be offered (6 visible > the 3-card target).
        app.agents[0].settled = true;
        app.agents[1].settled = true;
        app.agents[2].settled = true;
        draw_frame(&mut terminal, &mut app);
        let shrunk_text = sidebar_text(terminal.backend().buffer());
        assert!(shrunk_text.contains("Collapse"), "{shrunk_text}");
        assert!(
            shrunk_text.contains("Chat 4"),
            "all 6 remaining cards show after the shrink:\n{shrunk_text}"
        );
        assert!(
            !shrunk_text.contains("+3 more"),
            "nothing hides behind the cap anymore:\n{shrunk_text}"
        );

        // One click resets the group to 3 visible cards in a single step and
        // restores `+3 more` (6 - 3 = 3 hidden again).
        let less_btn = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                crate::app::ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiSidebarCollapseGroupMore { section, key },
                    ..
                } => Some((*rect, *section, key.clone())),
                _ => None,
            })
            .expect("collapse clickable row");
        assert!(less_btn.0.width > 0);
        app.handle_action(crate::keymap::Action::AiSidebarCollapseGroupMore {
            section: less_btn.1,
            key: less_btn.2,
        })
        .unwrap();
        draw_frame(&mut terminal, &mut app);
        let collapsed_text = sidebar_text(terminal.backend().buffer());
        assert!(collapsed_text.contains("+3 more"), "{collapsed_text}");
        assert!(
            !collapsed_text.contains("Chat 6"),
            "the 3 revealed cards hide again after one collapse:\n{collapsed_text}"
        );
        assert!(
            collapsed_text.contains("Chat 7"),
            "the 3rd newest card stays visible:\n{collapsed_text}"
        );
    }

    #[test]
    fn ai_tab_non_session_row_focus_keeps_chat_visible() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_sidebar_visible = true;
        app.ai_sidebar_collapsed = false;
        app.ai_sidebar_focused = true;
        app.agents[0].title = "Chat 1".into();
        app.agents[0].input.set_text("keep my draft".into());
        app.agents[0].scroll_offset = 4;
        app.agents[0].scroll_anchor_top = Some(9);
        let now = std::time::SystemTime::now();
        for i in 1..8 {
            let mut thread = crate::app::AgentThread::new(i, &format!("Chat {}", i + 1));
            thread.last_activity_at = now - std::time::Duration::from_secs(600 - (i as u64) * 10);
            app.agents.push(thread);
        }
        app.selected_agent = 0;

        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let draw_frame = |terminal: &mut Terminal<TestBackend>, app: &mut App| {
            terminal
                .draw(|frame| crate::ui::render(frame, app))
                .unwrap();
        };
        let sidebar = {
            draw_frame(&mut terminal, &mut app);
            app.ai_sidebar_rect.expect("sidebar rect")
        };
        let right_text = |buf: &ratatui::buffer::Buffer| -> String {
            (sidebar.y..sidebar.bottom())
                .map(|y| {
                    (sidebar.right()..120)
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let chat_panel_visible = |app: &App| -> bool {
            app.clickable_regions
                .iter()
                .any(|region| matches!(region, crate::app::ClickableRegion::ChatPane { .. }))
        };

        app.ai_sidebar_cursor = Some(crate::app::AiSidebarCursor::Agent(0));
        draw_frame(&mut terminal, &mut app);
        assert!(chat_panel_visible(&app));
        assert!(
            !right_text(terminal.backend().buffer()).contains("Select a conversation"),
            "focused conversation shows the chat, not the hint"
        );

        let header = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                crate::app::ClickableRegion::ActionButton {
                    action: crate::keymap::Action::AiSidebarToggleGroup { section, key },
                    ..
                } => Some((*section, key.clone())),
                _ => None,
            })
            .expect("workspace header row");

        app.ai_sidebar_collapsed_groups.remove(&header.1);
        app.ai_sidebar_cursor = Some(crate::app::AiSidebarCursor::GroupHeader {
            section: header.0,
            key: header.1.clone(),
        });
        draw_frame(&mut terminal, &mut app);
        let expanded_text = right_text(terminal.backend().buffer());
        assert!(
            !expanded_text.contains("Select a conversation"),
            "{expanded_text}"
        );
        assert!(chat_panel_visible(&app), "chat and input stay visible");

        app.ai_sidebar_collapsed_groups.insert(header.1.clone());
        draw_frame(&mut terminal, &mut app);
        let collapsed_text = right_text(terminal.backend().buffer());
        assert!(
            !collapsed_text.contains("Select a conversation"),
            "{collapsed_text}"
        );
        assert!(chat_panel_visible(&app));
        app.ai_sidebar_collapsed_groups.remove(&header.1);

        app.ai_sidebar_cursor = Some(crate::app::AiSidebarCursor::Shelf(
            crate::app::AiSidebarSection::Settled,
        ));
        draw_frame(&mut terminal, &mut app);
        assert!(!right_text(terminal.backend().buffer()).contains("Select a conversation"));
        assert!(chat_panel_visible(&app));

        for _ in 0..3 {
            app.handle_action(crate::keymap::Action::AiSidebarRevealGroupMore {
                section: header.0,
                key: header.1.clone(),
            })
            .unwrap();
        }
        draw_frame(&mut terminal, &mut app);
        assert!(!right_text(terminal.backend().buffer()).contains("Select a conversation"));
        assert!(chat_panel_visible(&app));

        let oldest = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                crate::app::ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AgentSelect(0),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("oldest chat card hit region");
        assert!(oldest.width > 0);
        app.handle_action(crate::keymap::Action::AgentSelect(0))
            .unwrap();
        draw_frame(&mut terminal, &mut app);
        assert!(chat_panel_visible(&app), "chat pane returns on card click");
        assert!(!right_text(terminal.backend().buffer()).contains("Select a conversation"));
        assert_eq!(app.selected_agent, 0);
        assert_eq!(
            app.ai_sidebar_cursor,
            Some(crate::app::AiSidebarCursor::Agent(0))
        );
        assert_eq!(
            app.agents[0].input.text(),
            "keep my draft",
            "draft restored"
        );

        app.handle_action(crate::keymap::Action::AiSidebarToggleGroup {
            section: header.0,
            key: header.1.clone(),
        })
        .unwrap();
        draw_frame(&mut terminal, &mut app);
        assert!(!right_text(terminal.backend().buffer()).contains("Select a conversation"));
        assert!(chat_panel_visible(&app));
    }

    #[test]
    fn ai_tab_pick_session_hint_yields_to_narrow_chat_only_layout() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_sidebar_visible = true;
        app.ai_sidebar_collapsed = false;
        app.ai_sidebar_focused = true;
        app.agents[0].title = "Chat 1".into();
        app.selected_agent = 0;
        // The Settled shelf header is always docked, so it is a valid cursor
        // without needing a workspace group key.
        app.ai_sidebar_cursor = Some(crate::app::AiSidebarCursor::Shelf(
            crate::app::AiSidebarSection::Settled,
        ));

        let mut terminal = Terminal::new(TestBackend::new(80, 40)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();
        app.handle_action(crate::keymap::Action::AiToggleSidebar)
            .unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();

        // Closing the narrow list leaves the full-width chat pane, even when
        // a shelf header was focused in the list.
        assert!(!app.ai_sidebar_focused);
        assert!(
            app.clickable_regions
                .iter()
                .any(|region| matches!(region, crate::app::ClickableRegion::ChatPane { .. })),
            "narrow layout keeps the chat pane"
        );
        let full_text: String = (0..40)
            .map(|y| {
                (0..80)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !full_text.contains("Select a conversation"),
            "narrow layout never shows the hint:\n{full_text}"
        );
    }

    #[test]
    fn sidebar_shelf_and_group_headers_match_card_focus_highlight() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_sidebar_visible = true;
        app.ai_sidebar_collapsed = false;
        app.ai_sidebar_focused = true;
        app.ai_sidebar_settled_expanded = true;
        app.ai_chat_empty = false;

        let mut working = crate::app::AgentThread::new(1, "Working chat");
        working.status = AiStatus::Waiting;
        working.task_started = Some(std::time::Instant::now());
        app.agents.push(working);

        let mut settled = crate::app::AgentThread::new(2, "Settled chat");
        settled.settled = true;
        app.agents.push(settled);

        let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();

        for (cursor, action) in [
            (
                crate::app::AiSidebarCursor::Shelf(crate::app::AiSidebarSection::Working),
                crate::keymap::Action::AiSidebarToggleWorking,
            ),
            (
                crate::app::AiSidebarCursor::Shelf(crate::app::AiSidebarSection::Settled),
                crate::keymap::Action::AiSidebarToggleSettled,
            ),
        ] {
            app.ai_sidebar_cursor = Some(cursor);
            terminal
                .draw(|frame| crate::ui::render(frame, &mut app))
                .unwrap();
            let rect = app
                .clickable_regions
                .iter()
                .find_map(|region| match region {
                    crate::app::ClickableRegion::ActionButton {
                        rect,
                        action: region_action,
                        ..
                    } if *region_action == action => Some(*rect),
                    _ => None,
                })
                .expect("shelf header clickable rect");
            let buf = terminal.backend().buffer();
            assert_eq!(buf[(rect.x, rect.y)].symbol(), "▌");
            assert_eq!(buf[(rect.x, rect.y)].fg, theme::PRIMARY);
            for x in rect.x..rect.right() {
                assert_eq!(
                    buf[(x, rect.y)].bg,
                    theme::SIDEBAR_FOCUSED_BG,
                    "focused shelf header should fill column {x} with SIDEBAR_FOCUSED_BG"
                );
            }
            assert_eq!(buf[(rect.x + 1, rect.y)].fg, theme::FG);
            assert!(
                buf[(rect.x + 1, rect.y)]
                    .modifier
                    .contains(ratatui::style::Modifier::BOLD)
            );
            assert_eq!(buf[(rect.right() - 2, rect.y)].fg, theme::PRIMARY);
            let previous_card = app
                .clickable_regions
                .iter()
                .find_map(|region| match region {
                    crate::app::ClickableRegion::ActionButton {
                        rect,
                        action: crate::keymap::Action::AgentSelect(0),
                        ..
                    } => Some(*rect),
                    _ => None,
                })
                .expect("previous conversation remains visible");
            assert_eq!(buf[(previous_card.x, previous_card.y)].symbol(), " ");
            assert_eq!(
                buf[(previous_card.x, previous_card.y)].bg,
                theme::SIDEBAR_BG
            );
        }
    }

    #[test]
    fn long_sidebar_group_header_keeps_space_before_count() {
        use ratatui::{Terminal, backend::TestBackend};
        let root = tempfile::tempdir().unwrap();
        let long_dir = root
            .path()
            .join("very-long-workspace-directory-name-exceeding-sidebar");
        std::fs::create_dir_all(&long_dir).unwrap();
        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_sidebar_visible = true;
        app.agents[0].member_dir = Some(long_dir);

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::render(frame, &mut app))
            .unwrap();

        let sidebar = app.ai_sidebar_rect.expect("sidebar rect");
        let header_row: String = (sidebar.x..sidebar.right())
            .map(|x| terminal.backend().buffer()[(x, sidebar.y)].symbol())
            .collect();
        assert!(
            header_row.contains("… 1 + "),
            "truncated group label must leave a space before the count: {header_row:?}"
        );
    }

    #[test]
    fn message_timestamps_format_today_vs_other_day_and_omit_when_missing() {
        use chrono::TimeZone;
        let now = chrono::Local::now();
        let today = now.date_naive();
        let same_day_ms = now.timestamp_millis();
        let formatted_today = format_message_timestamp(Some(same_day_ms), today).unwrap();
        assert_eq!(formatted_today.len(), 5, "same day should be HH:MM");
        assert_eq!(&formatted_today[2..3], ":");

        let yesterday = today - chrono::Duration::days(1);
        let yesterday_dt = chrono::Local
            .from_local_datetime(&yesterday.and_hms_opt(9, 5, 0).unwrap())
            .earliest()
            .unwrap();
        let formatted_other =
            format_message_timestamp(Some(yesterday_dt.timestamp_millis()), today).unwrap();
        assert_eq!(
            formatted_other,
            format!("{} 09:05", yesterday.format("%m-%d"))
        );
        assert_eq!(format_message_timestamp(None, today), None);

        // Legacy session messages without `timestamp_ms` deserialize cleanly and omit timestamps.
        let legacy: AiChatMessage = serde_json::from_str(
            r#"{"role":"User","content":"legacy","tool_calls":null,"tool_call_id":null,"reasoning_content":null,"source":null}"#,
        )
        .unwrap();
        assert_eq!(legacy.timestamp_ms, None);

        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].messages_mut().push(legacy);
        let first = build_chat_projection(&app, 80, 20, ChatPlacement::Tab);
        assert!(!line_text(&first.lines[0].line).contains(':'));

        // Updating timestamp_ms invalidates cache and renders the formatted timestamp.
        app.agents[0].messages_mut()[0].timestamp_ms = Some(same_day_ms);
        let updated = build_chat_projection(&app, 80, 20, ChatPlacement::Tab);
        assert!(
            line_text(&updated.lines[0].line).contains(&formatted_today),
            "header should show formatted timestamp: {}",
            line_text(&updated.lines[0].line)
        );
    }

    #[test]
    fn message_headers_show_inline_copy_button_after_timestamp_and_keep_reasoning_separate() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        app.agents[0].activity_details_expanded = true;
        let now_ms = chrono::Local::now().timestamp_millis();
        let expected_ts =
            format_message_timestamp(Some(now_ms), chrono::Local::now().date_naive()).unwrap();

        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::User,
            content: "Please check **this**".into(),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: Some(now_ms),
        });
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::Assistant,
            content: "Here is `raw` **markdown**.".into(),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: Some("thinking step".into()),
            source: None,
            activity: None,
            timestamp_ms: Some(now_ms),
        });

        let mut terminal = Terminal::new(TestBackend::new(90, 24)).unwrap();
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();

        let history = app.chat_history_rect.expect("chat history rect");
        let user_copy = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiCopyMessage(0),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("user message copy hitbox");
        let assistant_copy = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiCopyMessage(1),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("assistant message copy hitbox");
        let thought_toggle = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiToggleThought(1),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("reasoning toggle hitbox must remain intact");

        assert_ne!(
            thought_toggle.y, assistant_copy.y,
            "message copy button must sit on role_header row, not overwrite reasoning toggle row"
        );
        // Copy button is placed immediately after role + timestamp, not right-aligned at the edge.
        assert!(
            user_copy.right() < history.right().saturating_sub(10),
            "user copy button should sit inline right after timestamp: {user_copy:?} in {history:?}"
        );
        assert!(
            assistant_copy.right() < history.right().saturating_sub(10),
            "assistant copy button should sit inline right after timestamp: {assistant_copy:?} in {history:?}"
        );

        let buffer = terminal.backend().buffer();
        let row_str = |y: u16| -> String {
            (history.x..history.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect()
        };
        let user_row = row_str(user_copy.y);
        assert!(
            user_row.contains(&format!(
                "{expected_ts} {}",
                crate::markdown::CODE_COPY_LABEL
            )),
            "user header should show timestamp followed immediately by [copy]: {user_row:?}"
        );
        let assistant_row = row_str(assistant_copy.y);
        assert!(
            assistant_row.contains(&format!(
                "{expected_ts} {}",
                crate::markdown::CODE_COPY_LABEL
            )),
            "assistant header should show timestamp followed immediately by [copy]: {assistant_row:?}"
        );

        // Selection projection must never contain the overlaid [copy] label.
        let projection = build_chat_projection(
            &app,
            history.width as usize,
            history.height as usize,
            ChatPlacement::Tab,
        );
        assert!(
            projection
                .lines
                .iter()
                .all(|line| !line_text(&line.line).contains(crate::markdown::CODE_COPY_LABEL)),
            "[copy] must be overlaid after selection projection"
        );
    }

    #[test]
    fn sticky_previous_user_message_bar_appears_when_scrolled_past_and_jumps_on_click() {
        use ratatui::{Terminal, backend::TestBackend};
        let (mut app, _project, _store) = activity_test_app();
        let now_ms = chrono::Local::now().timestamp_millis();

        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::User,
            content: "First question line 1\nFirst question line 2".into(),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: Some(now_ms),
        });
        let long_reply = (1..=30)
            .map(|i| format!("Reply line {i} with enough text to scroll."))
            .collect::<Vec<_>>()
            .join("\n");
        app.agents[0].messages_mut().push(AiChatMessage {
            role: AiRole::Assistant,
            content: long_reply,
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: Some(now_ms),
        });

        let mut terminal = Terminal::new(TestBackend::new(80, 18)).unwrap();

        // At the bottom of a long reply, the user's question has scrolled off the top -> sticky bar shows.
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();
        let jump = app
            .clickable_regions
            .iter()
            .find_map(|region| match region {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiJumpToLine(target_line),
                    ..
                } => Some((*rect, *target_line)),
                _ => None,
            })
            .expect("sticky top bar should register AiJumpToLine when user prompt scrolled off");
        let (sticky_rect, target_line) = jump;
        assert_eq!(target_line, 0);
        let sticky_text: String = (sticky_rect.x..sticky_rect.right())
            .map(|x| terminal.backend().buffer()[(x, sticky_rect.y)].symbol())
            .collect();
        assert!(
            sticky_text.contains('↑') && sticky_text.contains("First question line 1"),
            "sticky bar should show ↑ and single-line preview of previous user prompt: {sticky_text:?}"
        );

        // Clicking the sticky bar jumps directly to the user prompt's line.
        app.handle_action(crate::keymap::Action::AiJumpToLine(target_line))
            .unwrap();
        assert_eq!(app.agent().scroll_anchor_top, Some(0));

        // Re-rendering at line 0: user prompt is now visible -> sticky bar disappears.
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();
        assert!(
            !app.clickable_regions.iter().any(|region| matches!(
                region,
                ClickableRegion::ActionButton {
                    action: crate::keymap::Action::AiJumpToLine(_),
                    ..
                }
            )),
            "sticky bar must hide when the user prompt is already visible at the top"
        );

        // Also works in Embedded placement (MindMap side panel).
        app.agent_mut().reset_scroll();
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Embedded);
            })
            .unwrap();
        assert!(
            app.clickable_regions.iter().any(|region| matches!(
                region,
                ClickableRegion::ActionButton {
                    action: crate::keymap::Action::AiJumpToLine(0),
                    ..
                }
            )),
            "sticky bar should also appear in MindMap embedded placement"
        );
    }

    fn terminal_screen_text(terminal: &ratatui::Terminal<ratatui::backend::TestBackend>) -> String {
        let buf = terminal.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_queue_dock_renders_multiple_items_overflow_and_per_row_actions() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = true;
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0]
            .chat
            .queue
            .push_back("FIRST_SUPPLEMENT".into());
        app.agents[0]
            .chat
            .queue
            .push_back("SECOND_SUPPLEMENT".into());
        app.agents[0]
            .chat
            .queue
            .push_back("THIRD_SUPPLEMENT".into());

        let mut terminal = Terminal::new(TestBackend::new(100, 26)).unwrap();
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();
        let screen = terminal_screen_text(&terminal);
        assert!(
            screen.contains("Queued 3:")
                && screen.contains("FIRST_SUPPLEMENT")
                && screen.contains("SECOND_SUPPLEMENT")
                && screen.contains("THIRD_SUPPLEMENT"),
            "all 3 queued messages must be visible:\n{screen}"
        );
        for idx in 0..3 {
            assert!(
                app.clickable_regions.iter().any(|r| matches!(
                    r,
                    ClickableRegion::ActionButton {
                        action: crate::keymap::Action::AiSendQueuedAt(i),
                        ..
                    } if *i == idx
                )),
                "queued row {idx} must expose clickable Send Now button"
            );
            assert!(
                app.clickable_regions.iter().any(|r| matches!(
                    r,
                    ClickableRegion::ActionButton {
                        action: crate::keymap::Action::AiEditQueuedAt(i),
                        ..
                    } if *i == idx
                )),
                "queued row {idx} must expose clickable Edit button"
            );
        }

        // Click Edit on the 2nd queued item; it moves into the composer while 1st & 3rd stay queued.
        let edit_second = app
            .clickable_regions
            .iter()
            .find_map(|r| match r {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiEditQueuedAt(1),
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("second queued row Edit hitbox");
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            edit_second.x + 1,
            edit_second.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert_eq!(app.agent().input.text(), "SECOND_SUPPLEMENT");
        assert_eq!(
            app.agent()
                .chat
                .queue
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            vec!["FIRST_SUPPLEMENT", "THIRD_SUPPLEMENT"]
        );

        // With 5 queued messages, top 3 rows show items and the 4th row reports "+2 more queued".
        app.agents[0]
            .chat
            .queue
            .push_back("FOURTH_SUPPLEMENT".into());
        app.agents[0]
            .chat
            .queue
            .push_back("FIFTH_SUPPLEMENT".into());
        app.agents[0]
            .chat
            .queue
            .push_back("SIXTH_SUPPLEMENT".into());
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();
        let overflow_screen = terminal_screen_text(&terminal);
        assert!(
            overflow_screen.contains("Queued 5:")
                && overflow_screen.contains("FIRST_SUPPLEMENT")
                && overflow_screen.contains("THIRD_SUPPLEMENT")
                && overflow_screen.contains("FOURTH_SUPPLEMENT")
                && overflow_screen.contains("+2 more queued"),
            "5 queued items must show first 3 plus overflow summary:\n{overflow_screen}"
        );
    }

    #[test]
    fn test_busy_composer_shows_followup_placeholder_and_clickable_now_button() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.ai_input_focused = true;
        app.agents[0].status = AiStatus::Waiting;
        app.agents[0]
            .partial_response_mut()
            .push_str("partial streaming output");

        // 1. Busy + empty composer shows dynamic follow-up placeholder.
        let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();
        let empty_screen = terminal_screen_text(&terminal);
        assert!(
            empty_screen.contains("Enter queue") && empty_screen.contains("Alt+Enter send now"),
            "busy empty composer must show follow-up hint placeholder:\n{empty_screen}"
        );

        // 2. Busy + non-empty composer exposes both Queue and Now buttons side by side.
        app.agent_mut()
            .input
            .set_text("interrupt with this fix".into());
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();
        let queue_rect = app
            .clickable_regions
            .iter()
            .find_map(|r| match r {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiSendMessage,
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("busy composer with text must expose Queue button");
        let now_rect = app
            .clickable_regions
            .iter()
            .find_map(|r| match r {
                ClickableRegion::ActionButton {
                    rect,
                    action: crate::keymap::Action::AiSendImmediately,
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("busy composer with text must expose Now button");
        assert!(
            now_rect.right() < queue_rect.x && now_rect.y == queue_rect.y,
            "Now button {now_rect:?} must sit left of Queue button {queue_rect:?} without overlap"
        );

        // 3. Clicking Now immediately interrupts and dispatches the message cleanly.
        app.handle_mouse_event(
            MouseEventKind::Down(MouseButton::Left),
            now_rect.x + 1,
            now_rect.y,
            KeyModifiers::NONE,
        )
        .unwrap();
        assert!(
            app.agent()
                .messages()
                .iter()
                .any(|m| m.role == AiRole::Assistant
                    && m.content.contains("partial streaming output")),
            "clicking Now must retain partial assistant output"
        );
        assert!(
            app.agent()
                .messages()
                .iter()
                .any(|m| m.role == AiRole::User && m.content == "interrupt with this fix"),
            "clicking Now must dispatch the composer message immediately"
        );
    }

    #[test]
    fn test_paused_multi_queue_keeps_resume_hint_visible() {
        use ratatui::{Terminal, backend::TestBackend};

        let (mut app, _project, _store) = activity_test_app();
        app.active_tab = crate::app::MainTab::Ai;
        app.agents[0].status = AiStatus::Error;
        app.agents[0].chat.queue.push_back("KEEP_FIRST".into());
        app.agents[0].chat.queue.push_back("KEEP_SECOND".into());

        let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
        terminal
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();
        let screen = terminal_screen_text(&terminal);
        assert!(
            screen.contains("Queued 2:")
                && screen.contains("KEEP_FIRST")
                && screen.contains("KEEP_SECOND")
                && screen.contains("Enter to resume queue"),
            "paused multi-item queue must display all items and resume hint:\n{screen}"
        );

        // On narrow panes (e.g. 60 cols with sidebar open), the first queued item
        // must remain readable instead of disappearing behind the resume hint.
        let mut narrow = Terminal::new(TestBackend::new(60, 24)).unwrap();
        narrow
            .draw(|frame| {
                app.clickable_regions.clear();
                render_chat_panel(frame, &mut app, frame.area(), true, ChatPlacement::Tab);
            })
            .unwrap();
        let narrow_screen = terminal_screen_text(&narrow);
        assert!(
            narrow_screen.contains("KEEP_FIRST") && narrow_screen.contains("KEEP_SECOND"),
            "narrow paused queue must keep item text visible:\n{narrow_screen}"
        );
    }
}
