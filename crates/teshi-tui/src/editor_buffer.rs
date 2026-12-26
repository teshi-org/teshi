use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ratatui::text::Line;
use ropey::Rope;

use teshi_core::gherkin_lang::GherkinLanguage;
use teshi_core::gherkin_lang::GherkinLanguages;
use teshi_core::highlight::{StepHighlightState, advance_highlight_state};

const HIGHLIGHT_CHECKPOINT_STRIDE: usize = 64;
const HIGHLIGHT_LINE_CACHE_CAP: usize = 256;

#[derive(Debug, Default)]
struct EditorRenderCache {
    version: u64,
    /// `highlight_checkpoints[k]` stores the `StepHighlightState` right before
    /// logical row `k * HIGHLIGHT_CHECKPOINT_STRIDE`.
    highlight_checkpoints: Vec<StepHighlightState>,
    /// Last queried `(row, state_before_row)` so sequential +/-1 line motion
    /// advances at most 1 line instead of rescanning from the stride boundary.
    last_highlight_query: Option<(usize, StepHighlightState)>,
    /// Cached `background_block_range` (`Some(result)` when computed for `version`).
    background_range: Option<Option<(usize, Option<usize>)>>,
    /// Viewport cache of highlighted rows: `row -> (state_before, state_after, line)`.
    highlighted_lines: HashMap<usize, (StepHighlightState, StepHighlightState, Rc<Line<'static>>)>,
}

fn next_buffer_version() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug)]
pub struct EditorBuffer {
    rope: Rope,
    lang_code: String,
    version: u64,
    render_cache: RefCell<EditorRenderCache>,
}

impl Clone for EditorBuffer {
    fn clone(&self) -> Self {
        Self {
            rope: self.rope.clone(),
            lang_code: self.lang_code.clone(),
            version: self.version,
            render_cache: RefCell::new(EditorRenderCache::default()),
        }
    }
}

impl EditorBuffer {
    pub fn from_string(content: String) -> Self {
        let code = GherkinLanguages::detect_from_content(&content).to_string();
        Self {
            rope: Rope::from_str(&content),
            lang_code: code,
            version: next_buffer_version(),
            render_cache: RefCell::new(EditorRenderCache::default()),
        }
    }

    /// Create a buffer from content with an explicit language code.
    ///
    /// Unlike [`from_string`], this does not auto-detect the language from
    /// the content — useful when the content is a slice that lacks the
    /// `# language:` directive (e.g. mindmap preview).
    pub fn from_string_with_lang(content: String, lang_code: String) -> Self {
        Self {
            rope: Rope::from_str(&content),
            lang_code,
            version: next_buffer_version(),
            render_cache: RefCell::new(EditorRenderCache::default()),
        }
    }

    /// Returns the [`StepHighlightState`] immediately before `target_row` in
    /// amortized O(1) time using stride checkpoints cached per buffer version.
    pub fn highlight_state_before(&self, target_row: usize) -> StepHighlightState {
        let target_row = target_row.min(self.line_count());
        if target_row == 0 {
            return StepHighlightState::default();
        }
        let lang = self.language();
        let mut cache = self.render_cache.borrow_mut();
        if cache.version != self.version {
            cache.version = self.version;
            cache.highlight_checkpoints.clear();
            cache.last_highlight_query = None;
            cache.background_range = None;
            cache.highlighted_lines.clear();
        }
        if let Some((cached_row, mut cached_state)) = cache.last_highlight_query {
            if cached_row == target_row {
                return cached_state;
            }
            if target_row > cached_row && target_row - cached_row <= HIGHLIGHT_CHECKPOINT_STRIDE {
                for r in cached_row..target_row {
                    let line = self.line_cow(r);
                    advance_highlight_state(&line, &mut cached_state, lang);
                }
                cache.last_highlight_query = Some((target_row, cached_state));
                return cached_state;
            }
        }
        if cache.highlight_checkpoints.is_empty() {
            cache
                .highlight_checkpoints
                .push(StepHighlightState::default());
        }
        let needed_checkpoint = target_row / HIGHLIGHT_CHECKPOINT_STRIDE;
        while cache.highlight_checkpoints.len() <= needed_checkpoint {
            let start_idx = cache.highlight_checkpoints.len() - 1;
            let start_row = start_idx * HIGHLIGHT_CHECKPOINT_STRIDE;
            let end_row = (start_row + HIGHLIGHT_CHECKPOINT_STRIDE).min(self.line_count());
            let mut state = cache.highlight_checkpoints[start_idx];
            for r in start_row..end_row {
                let line = self.line_cow(r);
                advance_highlight_state(&line, &mut state, lang);
            }
            cache.highlight_checkpoints.push(state);
        }
        let cp_row = needed_checkpoint * HIGHLIGHT_CHECKPOINT_STRIDE;
        let mut state = cache.highlight_checkpoints[needed_checkpoint];
        for r in cp_row..target_row {
            let line = self.line_cow(r);
            advance_highlight_state(&line, &mut state, lang);
        }
        cache.last_highlight_query = Some((target_row, state));
        state
    }

    /// Cached lookup for [`crate::bdd_nav::background_block_range`], invalidated
    /// automatically when `self.version` changes.
    pub fn cached_background_range(&self) -> Option<(usize, Option<usize>)> {
        let mut cache = self.render_cache.borrow_mut();
        if cache.version != self.version {
            cache.version = self.version;
            cache.highlight_checkpoints.clear();
            cache.last_highlight_query = None;
            cache.background_range = None;
            cache.highlighted_lines.clear();
        }
        if let Some(cached) = cache.background_range {
            return cached;
        }
        drop(cache);
        let computed = crate::bdd_nav::background_block_range(self);
        let mut cache = self.render_cache.borrow_mut();
        if cache.version == self.version {
            cache.background_range = Some(computed);
        }
        computed
    }

    /// Returns a cached syntax-highlighted `Rc<Line<'static>>` for `row`,
    /// advancing `state` to the state immediately after `row`.
    pub(crate) fn cached_highlight_line(
        &self,
        row: usize,
        state: &mut StepHighlightState,
    ) -> Rc<Line<'static>> {
        let state_before = *state;
        {
            let mut cache = self.render_cache.borrow_mut();
            if cache.version != self.version {
                cache.version = self.version;
                cache.highlight_checkpoints.clear();
                cache.last_highlight_query = None;
                cache.background_range = None;
                cache.highlighted_lines.clear();
            } else if let Some((cached_before, cached_after, line)) =
                cache.highlighted_lines.get(&row)
                && *cached_before == state_before
            {
                *state = *cached_after;
                return Rc::clone(line);
            }
        }
        let line_cow = self.line_cow(row);
        let highlighted =
            crate::highlight::highlight_line_with_state(&line_cow, state, self.language());
        let state_after = *state;
        let rc = Rc::new(highlighted);
        let mut cache = self.render_cache.borrow_mut();
        if cache.version == self.version {
            if cache.highlighted_lines.len() >= HIGHLIGHT_LINE_CACHE_CAP {
                cache.highlighted_lines.clear();
            }
            cache
                .highlighted_lines
                .insert(row, (state_before, state_after, Rc::clone(&rc)));
        }
        rc
    }

    /// Monotonically increasing version that changes on every buffer creation or mutation.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn language(&self) -> &GherkinLanguage {
        GherkinLanguages::global().get(&self.lang_code)
    }

    /// Get the language code (e.g. "en", "zh-CN").
    #[allow(dead_code)]
    pub fn lang_code(&self) -> &str {
        &self.lang_code
    }

    pub fn as_string(&self) -> String {
        self.rope.to_string()
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    pub fn line(&self, row: usize) -> String {
        if row >= self.line_count() {
            return String::new();
        }
        let mut line = self.rope.line(row).to_string();
        if line.ends_with('\n') {
            line.pop();
        }
        if line.ends_with('\r') {
            line.pop();
        }
        line
    }

    /// Borrows `row` without allocation when it lies within a single rope chunk.
    pub fn line_cow(&self, row: usize) -> std::borrow::Cow<'_, str> {
        if row >= self.line_count() {
            return std::borrow::Cow::Borrowed("");
        }
        if let Some(text) = self.rope.line(row).as_str() {
            let trimmed = text.strip_suffix('\n').unwrap_or(text);
            let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
            std::borrow::Cow::Borrowed(trimmed)
        } else {
            std::borrow::Cow::Owned(self.line(row))
        }
    }

    pub fn line_len_chars(&self, row: usize) -> usize {
        if row >= self.line_count() {
            return 0;
        }
        let slice = self.rope.line(row);
        let mut len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' {
            len -= 1;
        }
        if len > 0 && slice.char(len - 1) == '\r' {
            len -= 1;
        }
        len
    }

    pub fn clamp_col(&self, row: usize, col: usize) -> usize {
        col.min(self.line_len_chars(row))
    }

    /// Advances `self.version` while preserving cached highlight checkpoints
    /// strictly before `edited_row`, avoiding full-file rescans during typing.
    fn bump_version_from_row(&mut self, edited_row: usize) {
        let prev_version = self.version;
        self.version = next_buffer_version();
        let mut cache = self.render_cache.borrow_mut();
        if cache.version != prev_version {
            cache.version = self.version;
            cache.highlight_checkpoints.clear();
            cache.last_highlight_query = None;
            cache.background_range = None;
            cache.highlighted_lines.clear();
            return;
        }
        cache.version = self.version;
        let keep_checkpoints = (edited_row / HIGHLIGHT_CHECKPOINT_STRIDE) + 1;
        if cache.highlight_checkpoints.len() > keep_checkpoints {
            cache.highlight_checkpoints.truncate(keep_checkpoints);
        }
        cache.highlighted_lines.retain(|&row, _| row < edited_row);
        if let Some((cached_row, _)) = cache.last_highlight_query
            && cached_row > edited_row
        {
            cache.last_highlight_query = None;
        }
        if let Some(Some((_, end))) = cache.background_range
            && end.is_none_or(|e| edited_row <= e)
        {
            cache.background_range = None;
        } else if matches!(cache.background_range, Some(None)) {
            cache.background_range = None;
        }
    }

    /// Replaces the full logical line at `row` with `new_content` (no embedded newline).
    ///
    /// Preserves trailing newline when another line follows so the rope line structure stays valid.
    pub fn replace_line(&mut self, row: usize, new_content: &str) {
        let safe_row = row.min(self.line_count().saturating_sub(1));
        let has_next = safe_row + 1 < self.rope.len_lines();
        let start = self.rope.line_to_char(safe_row);
        let end = if has_next {
            self.rope.line_to_char(safe_row + 1)
        } else {
            self.rope.len_chars()
        };
        self.rope.remove(start..end);
        let insert = if has_next {
            format!("{new_content}\n")
        } else {
            new_content.to_string()
        };
        self.rope.insert(start, &insert);
        self.bump_version_from_row(safe_row);
    }

    pub fn insert_char(&mut self, row: usize, col: usize, ch: char) {
        let idx = self.line_col_to_char_idx(row, col);
        self.rope.insert_char(idx, ch);
        self.bump_version_from_row(row);
    }

    pub fn insert_str(&mut self, row: usize, col: usize, text: &str) {
        let idx = self.line_col_to_char_idx(row, col);
        self.rope.insert(idx, text);
        self.bump_version_from_row(row);
    }

    pub fn backspace(&mut self, row: usize, col: usize) -> (usize, usize, bool) {
        if row == 0 && col == 0 {
            return (0, 0, false);
        }

        if col > 0 {
            let idx = self.line_col_to_char_idx(row, col);
            self.rope.remove(idx - 1..idx);
            self.bump_version_from_row(row);
            return (row, col - 1, true);
        }

        let current_line_start = self.rope.line_to_char(row);
        let prev_row = row - 1;
        let prev_col = self.line_len_chars(prev_row);
        self.rope.remove(current_line_start - 1..current_line_start);
        self.bump_version_from_row(prev_row);
        (prev_row, prev_col, true)
    }

    pub fn delete(&mut self, row: usize, col: usize) -> bool {
        let idx = self.line_col_to_char_idx(row, col);
        if idx < self.rope.len_chars() {
            self.rope.remove(idx..idx + 1);
            self.bump_version_from_row(row);
            return true;
        }
        false
    }

    /// Replace the character range between two logical source positions and
    /// return the removed text. Positions use Unicode scalar indices, never
    /// display-cell offsets.
    pub fn replace_range(
        &mut self,
        start: (usize, usize),
        end: (usize, usize),
        replacement: &str,
    ) -> String {
        let ((start_row, start_col), (end_row, end_col)) =
            if start.0 < end.0 || (start.0 == end.0 && start.1 <= end.1) {
                (start, end)
            } else {
                (end, start)
            };
        let lo = self.line_col_to_char_idx(start_row, start_col);
        let hi = self.line_col_to_char_idx(end_row, end_col).max(lo);
        let removed = self.rope.slice(lo..hi).to_string();
        self.rope.remove(lo..hi);
        if !replacement.is_empty() {
            self.rope.insert(lo, replacement);
        }
        if lo != hi || !replacement.is_empty() {
            self.bump_version_from_row(start_row);
        }
        removed
    }

    /// Delete one logical source line, including its following newline when
    /// possible. The final remaining line becomes empty.
    pub fn delete_line(&mut self, row: usize) -> bool {
        if self.line_count() == 0 {
            return false;
        }
        let row = row.min(self.line_count().saturating_sub(1));
        let start = self.rope.line_to_char(row);
        let end = if row + 1 < self.rope.len_lines() {
            self.rope.line_to_char(row + 1)
        } else {
            self.rope.len_chars()
        };
        if start == end {
            return false;
        }
        self.rope.remove(start..end);
        self.bump_version_from_row(row);
        true
    }

    /// Insert a new line after `after_row` with `text` as its content.
    ///
    /// If `after_row` is beyond the last line, the text is appended at the end.
    /// A trailing newline is added so the inserted line becomes its own rope line.
    pub fn insert_line(&mut self, after_row: usize, text: &str) {
        if self.rope.len_chars() == 0 {
            self.rope.insert(0, text);
            self.bump_version_from_row(0);
            return;
        }
        let line_count = self.rope.len_lines();
        let safe_row = after_row.min(line_count.saturating_sub(1));
        let at_end = safe_row + 1 >= line_count;
        let insert_pos = if at_end {
            self.rope.len_chars()
        } else {
            self.rope.line_to_char(safe_row + 1)
        };
        // Mid-file: insert "text\n" (text first, then newline to separate from next line).
        // End-of-file: insert "\ntext" (newline first to end the last line, then text).
        let fragment = if at_end {
            format!("\n{text}")
        } else {
            format!("{text}\n")
        };
        self.rope.insert(insert_pos, &fragment);
        self.bump_version_from_row(safe_row);
    }

    fn line_col_to_char_idx(&self, row: usize, col: usize) -> usize {
        let safe_row = row.min(self.line_count() - 1);
        let line_start = self.rope.line_to_char(safe_row);
        let safe_col = self.clamp_col(safe_row, col);
        line_start + safe_col
    }

    /// Extract text from `(start_row, start_col)` to `(end_row, end_col)` inclusive.
    ///
    /// The two positions are normalised so the earlier position comes first
    /// regardless of the argument order. When the positions are equal, an
    /// empty string is returned.
    pub fn text_range(
        &self,
        (start_row, start_col): (usize, usize),
        (end_row, end_col): (usize, usize),
    ) -> String {
        let ((lo_row, lo_col), (hi_row, hi_col)) =
            if start_row < end_row || (start_row == end_row && start_col <= end_col) {
                ((start_row, start_col), (end_row, end_col))
            } else {
                ((end_row, end_col), (start_row, start_col))
            };
        if lo_row == hi_row && lo_col == hi_col {
            return String::new();
        }
        let mut lines: Vec<String> = Vec::with_capacity(hi_row - lo_row + 1);
        for row in lo_row..=hi_row {
            let line = self.line(row);
            let lo = if row == lo_row { lo_col } else { 0 };
            let hi = if row == hi_row {
                hi_col.min(line.chars().count())
            } else {
                line.chars().count()
            };
            let sliced: String = line.chars().skip(lo).take(hi.saturating_sub(lo)).collect();
            lines.push(sliced);
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::EditorBuffer;

    #[test]
    fn test_highlight_state_checkpoints_match_linear_scan_and_invalidate_on_edit() {
        let mut src = String::from("Feature: Checkpoints\n  Background:\n    Given seed\n\n");
        for i in 0..180 {
            src.push_str(&format!("  Scenario: S{i}\n"));
            src.push_str("    Given alpha\n");
            src.push_str("    And beta\n");
            src.push_str("    \"\"\"\n");
            src.push_str("    When inside docstring\n");
            src.push_str("    \"\"\"\n");
            src.push_str("    Then done\n");
        }
        let mut buf = EditorBuffer::from_string(src);
        let lang = buf.language();
        let mut expected = teshi_core::highlight::StepHighlightState::default();
        for row in 0..buf.line_count() {
            assert_eq!(
                buf.highlight_state_before(row),
                expected,
                "checkpoint mismatch at row {row}"
            );
            let line = buf.line_cow(row);
            teshi_core::highlight::advance_highlight_state(&line, &mut expected, lang);
        }
        // Mutate an early line to toggle a docstring and verify cache invalidation.
        buf.replace_line(4, "    \"\"\"");
        let lang_after = buf.language();
        let mut expected_after = teshi_core::highlight::StepHighlightState::default();
        for row in 0..20 {
            assert_eq!(
                buf.highlight_state_before(row),
                expected_after,
                "post-mutation mismatch at row {row}"
            );
            let line = buf.line_cow(row);
            teshi_core::highlight::advance_highlight_state(&line, &mut expected_after, lang_after);
        }
    }

    #[test]
    fn test_insert_delete_and_newline() {
        let mut buffer = EditorBuffer::from_string("Feature: x".to_string());
        buffer.insert_char(0, 8, '\n');
        buffer.insert_char(1, 0, 'A');
        assert_eq!(buffer.line(0), "Feature:");
        assert_eq!(buffer.line(1), "A x");
        assert!(buffer.delete(1, 0));
        assert_eq!(buffer.line(1), " x");
    }

    #[test]
    fn test_backspace_merges_lines() {
        let mut buffer = EditorBuffer::from_string("a\nb".to_string());
        let (row, col, changed) = buffer.backspace(1, 0);
        assert!(changed);
        assert_eq!((row, col), (0, 1));
        assert_eq!(buffer.as_string(), "ab");
    }

    #[test]
    fn test_replace_line_preserves_neighbors() {
        let mut buffer = EditorBuffer::from_string("a\nb\nc".to_string());
        buffer.replace_line(1, "B");
        assert_eq!(buffer.line(0), "a");
        assert_eq!(buffer.line(1), "B");
        assert_eq!(buffer.line(2), "c");
    }

    #[test]
    fn test_insert_line_mid_buffer() {
        let mut buffer = EditorBuffer::from_string("a\nb\nd".to_string());
        buffer.insert_line(1, "c");
        assert_eq!(buffer.line(0), "a");
        assert_eq!(buffer.line(1), "b");
        assert_eq!(buffer.line(2), "c");
        assert_eq!(buffer.line(3), "d");
        assert_eq!(buffer.line_count(), 4);
    }

    #[test]
    fn test_insert_line_at_end() {
        let mut buffer = EditorBuffer::from_string("a\nb".to_string());
        buffer.insert_line(10, "c");
        assert_eq!(buffer.line(2), "c");
        assert_eq!(buffer.line_count(), 3);
    }

    #[test]
    fn test_insert_line_empty_buffer() {
        let mut buffer = EditorBuffer::from_string(String::new());
        buffer.insert_line(0, "Feature: X");
        // For an empty rope we just set the content directly (no trailing newline).
        assert_eq!(buffer.as_string(), "Feature: X");
    }

    #[test]
    fn test_line_trims_crlf_trailing_cr() {
        let buffer = EditorBuffer::from_string("Given x\r\nThen y\r\n".to_string());
        assert_eq!(buffer.line(0), "Given x");
        assert_eq!(buffer.line(1), "Then y");
        assert_eq!(buffer.line_len_chars(0), "Given x".chars().count());
    }

    #[test]
    fn test_text_range_same_position_returns_empty() {
        let buffer = EditorBuffer::from_string("hello\nworld".to_string());
        assert_eq!(buffer.text_range((0, 0), (0, 0)), "");
        assert_eq!(buffer.text_range((1, 0), (1, 0)), "");
    }

    #[test]
    fn test_text_range_single_line() {
        let buffer = EditorBuffer::from_string("hello world".to_string());
        assert_eq!(buffer.text_range((0, 0), (0, 5)), "hello");
        assert_eq!(buffer.text_range((0, 6), (0, 11)), "world");
    }

    #[test]
    fn test_text_range_multi_line() {
        let buffer = EditorBuffer::from_string("aaa\nbbb\nccc".to_string());
        assert_eq!(buffer.text_range((0, 1), (2, 2)), "aa\nbbb\ncc");
    }

    #[test]
    fn test_text_range_reversed_order() {
        let buffer = EditorBuffer::from_string("aaa\nbbb".to_string());
        assert_eq!(buffer.text_range((1, 1), (0, 1)), "aa\nb");
    }

    #[test]
    fn test_text_range_full_lines() {
        let buffer = EditorBuffer::from_string("line1\nline2\nline3".to_string());
        assert_eq!(buffer.text_range((0, 0), (2, 5)), "line1\nline2\nline3");
    }

    #[test]
    fn test_replace_range_is_unicode_safe() {
        let mut buffer = EditorBuffer::from_string("你好🙂世界".to_string());
        let removed = buffer.replace_range((0, 2), (0, 3), "Teshi");
        assert_eq!(removed, "🙂");
        assert_eq!(buffer.as_string(), "你好Teshi世界");
    }

    #[test]
    fn test_delete_line_preserves_following_source() {
        let mut buffer = EditorBuffer::from_string("a\nb\nc".to_string());
        assert!(buffer.delete_line(1));
        assert_eq!(buffer.as_string(), "a\nc");
        assert!(buffer.delete_line(1));
        assert_eq!(buffer.as_string(), "a\n");
    }

    #[test]
    fn test_cached_highlight_and_incremental_checkpoints_match_fresh_scan() {
        let mut src = String::from("Feature: Cache\n  Scenario: S\n");
        for i in 0..150 {
            src.push_str(&format!("    Given step {i}\n"));
        }
        let mut buf = EditorBuffer::from_string(src);
        let mut st = buf.highlight_state_before(100);
        let _ = buf.cached_highlight_line(100, &mut st);
        // Edit a line at row 95 and verify highlight state & cached lines match a fresh buffer.
        buf.insert_str(95, 0, "\"\"\"\n");
        let fresh = EditorBuffer::from_string(buf.as_string());
        for row in [0usize, 64, 94, 95, 96, 100, 140] {
            let mut st_cached = buf.highlight_state_before(row);
            let mut st_fresh = fresh.highlight_state_before(row);
            assert_eq!(st_cached, st_fresh, "state before row {row}");
            let line_cached = buf.cached_highlight_line(row, &mut st_cached);
            let line_fresh = fresh.cached_highlight_line(row, &mut st_fresh);
            assert_eq!(line_cached, line_fresh, "highlighted line at row {row}");
            assert_eq!(st_cached, st_fresh, "state after row {row}");
        }
    }
}
