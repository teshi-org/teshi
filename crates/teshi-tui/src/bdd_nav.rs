//! BDD/Gherkin navigation helpers for step-focused editor navigation and editing ranges.
use std::ops::Range;

use crate::editor_buffer::EditorBuffer;
use teshi_core::gherkin_lang::{GherkinLanguage, StepKeywordType, StructuralType};

/// Collects row indices (ascending) for step-only navigation.
pub fn bdd_step_rows(buffer: &EditorBuffer) -> Vec<usize> {
    let lang = buffer.language();
    let mut out = Vec::new();
    for row in 0..buffer.line_count() {
        let line = buffer.line_cow(row);
        if step_edit_start_col(&line, lang).is_some() {
            out.push(row);
        }
    }
    out
}

/// Returns the smallest node row strictly greater than `current_row`, if any.
pub fn next_node_row(rows: &[usize], current_row: usize) -> Option<usize> {
    let idx = rows.partition_point(|&r| r <= current_row);
    rows.get(idx).copied()
}

/// Returns the greatest node row strictly less than `current_row`, if any.
pub fn prev_node_row(rows: &[usize], current_row: usize) -> Option<usize> {
    let idx = rows.partition_point(|&r| r < current_row);
    idx.checked_sub(1).and_then(|i| rows.get(i).copied())
}

/// Returns the leading indent column if `line` is an editable `@tag`, data table
/// row (`| ... |`), or DocString fence (`"""` / ```` ``` ````).
pub fn gherkin_tag_table_or_docstring_col(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('@')
        || trimmed.starts_with('|')
        || trimmed.starts_with("\"\"\"")
        || trimmed.starts_with("```")
    {
        let leading = line.chars().count() - trimmed.chars().count();
        Some(leading)
    } else {
        None
    }
}

fn is_step_or_background_line(line: &str, lang: &GherkinLanguage) -> bool {
    step_edit_start_col(line, lang).is_some() || is_background_header_line(line, lang)
}

fn is_navigable_editor_line(line: &str, lang: &GherkinLanguage) -> bool {
    is_step_or_background_line(line, lang)
        || gherkin_tag_table_or_docstring_col(line).is_some()
        || lang
            .match_structural_prefix(line.trim_start())
            .is_some_and(|(_, st)| matches!(st, StructuralType::Examples | StructuralType::Rule))
}

/// Finds the next navigable editor row strictly after `current_row`, skipping
/// `hidden` folded rows. When `include_gherkin_extras` is `true` (body focus),
/// includes `@tag`, `Rule:`, `Examples:`, data table rows, and DocString fences;
/// when `false` (keyword rail focus), hops step/Background blocks cleanly.
pub fn next_bdd_editor_nav_row_with_extras(
    buffer: &EditorBuffer,
    current_row: usize,
    hidden: &std::collections::HashSet<usize>,
    include_gherkin_extras: bool,
) -> Option<usize> {
    let lang = buffer.language();
    let line_count = buffer.line_count();
    for row in current_row.saturating_add(1)..line_count {
        if !hidden.is_empty() && hidden.contains(&row) {
            continue;
        }
        let line = buffer.line_cow(row);
        let matched = if include_gherkin_extras {
            is_navigable_editor_line(&line, lang)
        } else {
            is_step_or_background_line(&line, lang)
        };
        if matched {
            return Some(row);
        }
    }
    None
}

/// Finds the previous navigable editor row strictly before `current_row`.
pub fn prev_bdd_editor_nav_row_with_extras(
    buffer: &EditorBuffer,
    current_row: usize,
    hidden: &std::collections::HashSet<usize>,
    include_gherkin_extras: bool,
) -> Option<usize> {
    let lang = buffer.language();
    let start = current_row.min(buffer.line_count());
    for row in (0..start).rev() {
        if !hidden.is_empty() && hidden.contains(&row) {
            continue;
        }
        let line = buffer.line_cow(row);
        let matched = if include_gherkin_extras {
            is_navigable_editor_line(&line, lang)
        } else {
            is_step_or_background_line(&line, lang)
        };
        if matched {
            return Some(row);
        }
    }
    None
}

/// Finds the next navigable editor row (`step`, `Background:`, `Examples:`, `Rule:`,
/// `@tag`, data table row, or DocString fence) strictly after `current_row`,
/// skipping any `hidden` folded rows without scanning the whole buffer.
#[cfg(test)]
pub fn next_bdd_editor_nav_row(
    buffer: &EditorBuffer,
    current_row: usize,
    hidden: &std::collections::HashSet<usize>,
) -> Option<usize> {
    next_bdd_editor_nav_row_with_extras(buffer, current_row, hidden, true)
}

/// Finds the previous navigable editor row (`step`, `Background:`, `Examples:`, `Rule:`,
/// `@tag`, data table row, or DocString fence) strictly before `current_row`,
/// skipping any `hidden` folded rows without scanning the whole buffer.
#[cfg(test)]
pub fn prev_bdd_editor_nav_row(
    buffer: &EditorBuffer,
    current_row: usize,
    hidden: &std::collections::HashSet<usize>,
) -> Option<usize> {
    prev_bdd_editor_nav_row_with_extras(buffer, current_row, hidden, true)
}

/// Ends the free-text block after `Feature:`: the next structural header or a step line.
fn feature_description_terminator(trimmed: &str, lang: &GherkinLanguage) -> bool {
    lang.is_step_line(trimmed)
        || lang
            .match_structural_prefix(trimmed)
            .is_some_and(|(_, st)| {
                matches!(
                    st,
                    StructuralType::Feature
                        | StructuralType::Background
                        | StructuralType::Scenario
                        | StructuralType::ScenarioOutline
                        | StructuralType::Examples
                )
            })
}

/// One entry per buffer row: line is feature prose (between `Feature:` and the next structural block).
#[cfg(test)]
pub fn feature_narrative_row_flags(buffer: &EditorBuffer) -> Vec<bool> {
    let lang = buffer.language();
    let n = buffer.line_count();
    let mut flags = vec![false; n];
    let mut in_feature_description = false;
    for (row, flag) in flags.iter_mut().enumerate() {
        let line = buffer.line_cow(row);
        let trimmed = line.trim_start();
        if lang
            .match_structural_prefix(trimmed)
            .is_some_and(|(_, st)| st == StructuralType::Feature)
        {
            in_feature_description = true;
            continue;
        }
        if in_feature_description {
            if feature_description_terminator(trimmed, lang) {
                in_feature_description = false;
            } else {
                *flag = true;
            }
        }
    }
    flags
}

/// `true` when `row` is navigable and editable feature description text (not the `Feature:` header line).
///
/// Walks backward from `row` in O(distance to nearest structural/step line)
/// instead of allocating a full-file flag vector on every frame.
pub fn is_feature_narrative_row(buffer: &EditorBuffer, row: usize) -> bool {
    if row >= buffer.line_count() {
        return false;
    }
    let lang = buffer.language();
    let cur = buffer.line_cow(row);
    let cur_trimmed = cur.trim_start();
    if feature_description_terminator(cur_trimmed, lang) {
        return false;
    }
    for r in (0..row).rev() {
        let line = buffer.line_cow(r);
        let trimmed = line.trim_start();
        if lang
            .match_structural_prefix(trimmed)
            .is_some_and(|(_, st)| st == StructuralType::Feature)
        {
            return true;
        }
        if feature_description_terminator(trimmed, lang) {
            return false;
        }
    }
    false
}

/// First UTF-8 column where the header title starts (after `Feature:` / `Scenario:` / … and one optional space).
///
/// Applies only to editable headers (`Feature:`, `Scenario:`, `Scenario Outline:`, `Examples:`), not `Background:`.
pub fn header_title_edit_start_col(line: &str, lang: &GherkinLanguage) -> Option<usize> {
    let trimmed = line.trim_start();
    let leading = line.len().saturating_sub(trimmed.len());
    if let Some((matched, st)) = lang.match_structural_prefix(trimmed) {
        match st {
            StructuralType::Feature
            | StructuralType::Rule
            | StructuralType::Scenario
            | StructuralType::ScenarioOutline
            | StructuralType::Examples => {
                let kw_len = matched.chars().count();
                let mut col = leading + kw_len;
                let rest = &trimmed[matched.len()..];
                if rest.starts_with(' ') {
                    col += 1;
                }
                Some(col)
            }
            _ => None,
        }
    } else {
        None
    }
}

/// UTF-8 column range of the leading structural keyword (including `:`), if any.
pub fn structural_prefix_char_range(line: &str, lang: &GherkinLanguage) -> Option<Range<usize>> {
    let trimmed = line.trim_start();
    let leading = line.len().saturating_sub(trimmed.len());
    let (matched, _st) = lang.match_structural_prefix(trimmed)?;
    let end = leading + matched.chars().count();
    Some(leading..end)
}

/// `true` when `line` is a `Background:` / localized background header.
pub fn is_background_header_line(line: &str, lang: &GherkinLanguage) -> bool {
    lang.match_structural_prefix(line.trim_start())
        .is_some_and(|(_, st)| st == StructuralType::Background)
}

/// Row indices for editor ↑↓ navigation: steps, `Background:`, `Examples:`,
/// `Rule:`, `@tag`, data tables, and DocString fences.
pub fn bdd_editor_nav_rows(buffer: &EditorBuffer) -> Vec<usize> {
    let lang = buffer.language();
    let mut rows = Vec::new();
    for row in 0..buffer.line_count() {
        let line = buffer.line_cow(row);
        if is_navigable_editor_line(&line, lang) {
            rows.push(row);
        }
    }
    rows
}

/// The feature's `Background:` block as a half-open row range: `(header_row,
/// end_row)`. `end_row` is `None` when no scenario boundary follows the
/// header, meaning the block runs to the end of the buffer.
///
/// Computed with a single buffer walk: callers that ask about many rows
/// (for example the editor renderer's per-row dim check) must hoist this out
/// of their loop instead of re-deriving the range per row, which used to
/// rescan the whole buffer once per visible row.
pub fn background_block_range(buffer: &EditorBuffer) -> Option<(usize, Option<usize>)> {
    let lang = buffer.language();
    let bg_row =
        (0..buffer.line_count()).find(|&r| is_background_header_line(&buffer.line_cow(r), lang))?;
    let mut end = None;
    for r in (bg_row + 1)..buffer.line_count() {
        if is_scenario_boundary(buffer.line_cow(r).trim_start(), lang) {
            end = Some(r);
            break;
        }
    }
    Some((bg_row, end))
}

/// First editable UTF-8 column for the navigable "body": step text, supported
/// header title, `@tag`, data table row, or DocString fence.
pub fn line_body_edit_min_col(line: &str, lang: &GherkinLanguage) -> Option<usize> {
    step_edit_start_col(line, lang)
        .or_else(|| header_title_edit_start_col(line, lang))
        .or_else(|| gherkin_tag_table_or_docstring_col(line))
}

/// Like [`line_body_edit_min_col`], including feature description rows (whole line from column `0`).
pub fn line_body_edit_min_col_in_buffer(buffer: &EditorBuffer, row: usize) -> Option<usize> {
    if is_feature_narrative_row(buffer, row) {
        return Some(0);
    }
    line_body_edit_min_col(&buffer.line(row), buffer.language())
}

/// UTF-8 range highlighted for body/title focus in the editor (step line or editable header).
pub fn nav_body_char_range(line: &str, lang: &GherkinLanguage) -> Option<Range<usize>> {
    let end = line.chars().count();
    line_body_edit_min_col(line, lang).map(|s| s..end)
}

/// Full-line body range for feature narrative rows; otherwise same as [`nav_body_char_range`].
pub fn nav_body_char_range_in_buffer(
    buffer: &EditorBuffer,
    row: usize,
    line: &str,
) -> Option<Range<usize>> {
    let end = line.chars().count();
    if is_feature_narrative_row(buffer, row) {
        return Some(0..end);
    }
    nav_body_char_range(line, buffer.language())
}

/// Returns the first UTF-8 character column where step body text starts, or `None` if not a step line.
pub fn step_edit_start_col(line: &str, lang: &GherkinLanguage) -> Option<usize> {
    let trimmed = line.trim_start();
    let leading = line.len().saturating_sub(trimmed.len());
    if let Some((matched, _ty)) = lang.match_step_prefix(trimmed) {
        let mut col = leading + matched.chars().count();
        let rest = &trimmed[matched.len()..];
        if rest.starts_with(' ') {
            col += 1;
        }
        return Some(col);
    }
    None
}

/// Returns the index into the language's (non-wildcard) step keywords for the leading step keyword, if any.
pub fn current_step_keyword_index(line: &str, lang: &GherkinLanguage) -> Option<usize> {
    let trimmed = line.trim_start();
    let (matched, _ty) = lang.match_step_prefix(trimmed)?;
    // Skip wildcard "*" entries — they are not pickable
    lang.all_step_keywords()
        .iter()
        .filter(|kw| kw.as_str() != "*")
        .position(|kw| kw.as_str() == matched)
}

/// Replaces the leading step keyword with `new_keyword`, preserving indentation and the rest of the line.
///
/// Returns `None` if the line does not start with a known step keyword.
pub fn replace_step_keyword_line(
    line: &str,
    new_keyword: &str,
    lang: &GherkinLanguage,
) -> Option<String> {
    let trimmed = line.trim_start();
    let leading = line.len().saturating_sub(trimmed.len());
    let leading_s = line.get(..leading).unwrap_or("");
    if let Some((matched, _ty)) = lang.match_step_prefix(trimmed) {
        let rest = &trimmed[matched.len()..];
        let new_trimmed = format!("{new_keyword}{rest}");
        return Some(format!("{leading_s}{new_trimmed}"));
    }
    None
}

fn leading_whitespace(line: &str) -> String {
    line.chars().take_while(|ch| ch.is_whitespace()).collect()
}

fn is_feature_header(trimmed: &str, lang: &GherkinLanguage) -> bool {
    lang.match_structural_prefix(trimmed)
        .is_some_and(|(_, st)| st == StructuralType::Feature)
}

fn is_scenario_header(trimmed: &str, lang: &GherkinLanguage) -> bool {
    lang.match_structural_prefix(trimmed)
        .is_some_and(|(_, st)| {
            matches!(
                st,
                StructuralType::Scenario | StructuralType::ScenarioOutline
            )
        })
}

fn is_scenario_boundary(trimmed: &str, lang: &GherkinLanguage) -> bool {
    is_feature_header(trimmed, lang)
        || lang
            .match_structural_prefix(trimmed)
            .is_some_and(|(_, st)| st == StructuralType::Background)
        || is_scenario_header(trimmed, lang)
}

fn scenario_block_end(buffer: &EditorBuffer, scenario_row: usize) -> usize {
    let lang = buffer.language();
    let mut row = scenario_row + 1;
    while row < buffer.line_count() {
        let line = buffer.line(row);
        if row + 1 == buffer.line_count() && line.is_empty() {
            break;
        }
        if is_scenario_boundary(line.trim_start(), lang) {
            break;
        }
        row += 1;
    }
    row
}

fn step_block_end(buffer: &EditorBuffer, step_row: usize) -> usize {
    let lang = buffer.language();
    let scenario_row = scenario_header_for_row(buffer, step_row).unwrap_or(step_row);
    let scenario_end = scenario_block_end(buffer, scenario_row);
    let mut row = step_row + 1;
    while row < scenario_end {
        let line = buffer.line(row);
        let trimmed = line.trim_start();
        if step_edit_start_col(&line, lang).is_some() || is_scenario_boundary(trimmed, lang) {
            break;
        }
        row += 1;
    }
    row
}

fn line_vec(buffer: &EditorBuffer) -> (Vec<String>, bool) {
    let text = buffer.as_string();
    let trailing_newline = text.ends_with('\n');
    let mut lines = (0..buffer.line_count())
        .map(|row| buffer.line(row))
        .collect::<Vec<_>>();
    if trailing_newline && lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    (lines, trailing_newline)
}

fn write_line_vec(buffer: &mut EditorBuffer, lines: Vec<String>, trailing_newline: bool) {
    let normalized = if lines.is_empty() {
        String::new()
    } else {
        let mut text = lines.join("\n");
        if trailing_newline {
            text.push('\n');
        }
        text
    };
    *buffer = EditorBuffer::from_string(normalized);
}

fn insert_lines(lines: &mut Vec<String>, at: usize, new_lines: &[String]) {
    lines.splice(at..at, new_lines.iter().cloned());
}

fn remove_range(lines: &mut Vec<String>, range: Range<usize>) {
    lines.drain(range);
    if lines.is_empty() {
        lines.push(String::new());
    }
}

pub fn step_block_lines(buffer: &EditorBuffer, step_row: usize) -> Option<Vec<String>> {
    let lang = buffer.language();
    let start = step_row.min(buffer.line_count().saturating_sub(1));
    step_edit_start_col(&buffer.line(start), lang)?;
    let end = step_block_end(buffer, start);
    Some((start..end).map(|row| buffer.line(row)).collect())
}

fn default_step_line(buffer: &EditorBuffer, scenario_row: usize) -> String {
    let lang = buffer.language();
    if let Some(first_step_row) = scenario_step_rows(buffer, scenario_row).first().copied() {
        let line = buffer.line(first_step_row);
        let start = step_edit_start_col(&line, lang).unwrap_or_else(|| line.chars().count());
        let prefix: String = line.chars().take(start).collect();
        return prefix;
    }
    let line = buffer.line(scenario_row);
    let indent = leading_whitespace(&line);
    let given = lang.primary_text(StepKeywordType::Given);
    format!("{indent}  {given} ")
}

/// Returns the `Scenario:` / `Scenario Outline:` row that owns `row`, if any.
pub fn scenario_header_for_row(buffer: &EditorBuffer, row: usize) -> Option<usize> {
    let lang = buffer.language();
    if row >= buffer.line_count() {
        return None;
    }
    for candidate in (0..=row).rev() {
        let line = buffer.line_cow(candidate);
        let trimmed = line.trim_start();
        if is_scenario_header(trimmed, lang) {
            return Some(candidate);
        }
        if candidate != row
            && (is_feature_header(trimmed, lang)
                || lang
                    .match_structural_prefix(trimmed)
                    .is_some_and(|(_, st)| st == StructuralType::Background))
        {
            break;
        }
    }
    None
}

/// Returns step-header rows in the current scenario block.
pub fn scenario_step_rows(buffer: &EditorBuffer, scenario_row: usize) -> Vec<usize> {
    let lang = buffer.language();
    if scenario_row >= buffer.line_count() {
        return Vec::new();
    }
    let line = buffer.line(scenario_row);
    if !is_scenario_header(line.trim_start(), lang) {
        return Vec::new();
    }
    let mut rows = Vec::new();
    let end = scenario_block_end(buffer, scenario_row);
    for row in (scenario_row + 1)..end {
        let line = buffer.line(row);
        if step_edit_start_col(&line, lang).is_some() {
            rows.push(row);
        }
    }
    rows
}

/// Returns all non-header rows inside a scenario block.
pub fn scenario_content_rows(buffer: &EditorBuffer, scenario_row: usize) -> Vec<usize> {
    let lang = buffer.language();
    if scenario_row >= buffer.line_count() {
        return Vec::new();
    }
    let line = buffer.line(scenario_row);
    if !is_scenario_header(line.trim_start(), lang) {
        return Vec::new();
    }
    ((scenario_row + 1)..scenario_block_end(buffer, scenario_row)).collect()
}

/// Inserts a new step after the current step (or directly under the current scenario header).
pub fn insert_step_below(buffer: &mut EditorBuffer, row: usize) -> Option<usize> {
    let lang = buffer.language();
    let scenario_row = scenario_header_for_row(buffer, row)?;
    let new_line = default_step_line(buffer, scenario_row);
    let insert_at = if step_edit_start_col(&buffer.line(row), lang).is_some() {
        step_block_end(buffer, row)
    } else {
        scenario_row + 1
    };
    let (mut lines, trailing_newline) = line_vec(buffer);
    insert_lines(&mut lines, insert_at, &[new_line]);
    write_line_vec(buffer, lines, trailing_newline);
    Some(insert_at)
}

/// Inserts a new step before the current step (or as the first step in the current scenario).
pub fn insert_step_above(buffer: &mut EditorBuffer, row: usize) -> Option<usize> {
    let lang = buffer.language();
    let scenario_row = scenario_header_for_row(buffer, row)?;
    let new_line = default_step_line(buffer, scenario_row);
    let insert_at = if step_edit_start_col(&buffer.line(row), lang).is_some() {
        row
    } else {
        scenario_row + 1
    };
    let (mut lines, trailing_newline) = line_vec(buffer);
    insert_lines(&mut lines, insert_at, &[new_line]);
    write_line_vec(buffer, lines, trailing_newline);
    Some(insert_at)
}

/// Inserts a new scenario header after the current scenario block.
pub fn insert_scenario_after_current(buffer: &mut EditorBuffer, row: usize) -> Option<usize> {
    let scenario_row = scenario_header_for_row(buffer, row)?;
    let line = buffer.line(scenario_row);
    let indent = leading_whitespace(&line);
    let scenario_kw = buffer
        .language()
        .primary_structural(StructuralType::Scenario);
    let insert_at = scenario_block_end(buffer, scenario_row);
    let new_line = format!("{indent}{scenario_kw} ");
    let (mut lines, trailing_newline) = line_vec(buffer);
    insert_lines(&mut lines, insert_at, &[new_line]);
    write_line_vec(buffer, lines, trailing_newline);
    Some(insert_at)
}

/// Deletes the full current step block, including attached doc-string / table rows.
pub fn delete_step(buffer: &mut EditorBuffer, row: usize) -> Option<usize> {
    let lang = buffer.language();
    let line = buffer.line(row);
    step_edit_start_col(&line, lang)?;
    let start = row;
    let end = step_block_end(buffer, row);
    let (mut lines, trailing_newline) = line_vec(buffer);
    remove_range(&mut lines, start..end);
    write_line_vec(buffer, lines, trailing_newline);
    Some(start.saturating_sub(1))
}

/// Deletes the full current scenario block, including all steps and examples.
pub fn delete_scenario_block(buffer: &mut EditorBuffer, scenario_row: usize) -> Option<usize> {
    let lang = buffer.language();
    let line = buffer.line(scenario_row);
    if !is_scenario_header(line.trim_start(), lang) {
        return None;
    }
    let end = scenario_block_end(buffer, scenario_row);
    let (mut lines, trailing_newline) = line_vec(buffer);
    remove_range(&mut lines, scenario_row..end);
    write_line_vec(buffer, lines, trailing_newline);
    Some(scenario_row.saturating_sub(1))
}

/// Swaps the current full step block with the previous step block in the same scenario.
pub fn swap_step_with_prev(buffer: &mut EditorBuffer, row: usize) -> Option<usize> {
    let lang = buffer.language();
    let scenario_row = scenario_header_for_row(buffer, row)?;
    step_edit_start_col(&buffer.line(row), lang)?;
    let steps = scenario_step_rows(buffer, scenario_row);
    let index = steps.iter().position(|&step_row| step_row == row)?;
    if index == 0 {
        return None;
    }
    let prev_row = steps[index - 1];
    let prev_end = step_block_end(buffer, prev_row);
    let current_end = step_block_end(buffer, row);
    let (mut lines, trailing_newline) = line_vec(buffer);
    let prev_block: Vec<String> = lines[prev_row..prev_end].to_vec();
    let current_block: Vec<String> = lines[row..current_end].to_vec();
    lines.splice(
        prev_row..current_end,
        current_block.into_iter().chain(prev_block),
    );
    write_line_vec(buffer, lines, trailing_newline);
    Some(prev_row)
}

/// Swaps the current full step block with the next step block in the same scenario.
pub fn swap_step_with_next(buffer: &mut EditorBuffer, row: usize) -> Option<usize> {
    let lang = buffer.language();
    let scenario_row = scenario_header_for_row(buffer, row)?;
    step_edit_start_col(&buffer.line(row), lang)?;
    let steps = scenario_step_rows(buffer, scenario_row);
    let index = steps.iter().position(|&step_row| step_row == row)?;
    let next_row = *steps.get(index + 1)?;
    let current_end = step_block_end(buffer, row);
    let next_end = step_block_end(buffer, next_row);
    let (mut lines, trailing_newline) = line_vec(buffer);
    let current_block: Vec<String> = lines[row..current_end].to_vec();
    let next_block: Vec<String> = lines[next_row..next_end].to_vec();
    let next_block_len = next_block.len();
    lines.splice(row..next_end, next_block.into_iter().chain(current_block));
    write_line_vec(buffer, lines, trailing_newline);
    Some(row + next_block_len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_buffer::EditorBuffer;

    fn en() -> &'static GherkinLanguage {
        teshi_core::gherkin_lang::GherkinLanguages::global().get("en")
    }

    #[test]
    fn test_feature_narrative_rows() {
        let buf = EditorBuffer::from_string(
            "Feature: T\n  One\n  Two\nBackground:\n  Given x\n".to_string(),
        );
        let flags = feature_narrative_row_flags(&buf);
        assert!(!flags[0]);
        assert!(flags[1] && flags[2]);
        assert!(!flags[3]);
        assert_eq!(line_body_edit_min_col_in_buffer(&buf, 1), Some(0));
    }

    #[test]
    fn test_bdd_step_rows_only_steps() {
        let buf = EditorBuffer::from_string(
            "Feature: A\n  Scenario: S\n  Given a\n  Scenario: T\n  When b\n".to_string(),
        );
        assert_eq!(bdd_step_rows(&buf), vec![2, 4]);
    }

    #[test]
    fn test_bdd_editor_nav_rows_includes_background_header() {
        let buf = EditorBuffer::from_string(
            "Feature: A\n  Background:\n    Given shared\n  Scenario: S\n    When b\n".to_string(),
        );
        assert_eq!(bdd_editor_nav_rows(&buf), vec![1, 2, 4]);
        assert_eq!(
            structural_prefix_char_range(&buf.line(1), en()),
            Some(2..13)
        );
    }

    #[test]
    fn test_background_header_line_zh() {
        let zh = teshi_core::gherkin_lang::GherkinLanguages::global().get("zh-CN");
        let line = "  背景:";
        assert!(is_background_header_line(line, zh));
        assert_eq!(
            structural_prefix_char_range(line, zh),
            Some(2..(2 + "背景:".chars().count()))
        );
    }

    #[test]
    fn test_next_prev_node_row() {
        let rows = vec![1, 3, 5];
        assert_eq!(next_node_row(&rows, 0), Some(1));
        assert_eq!(next_node_row(&rows, 1), Some(3));
        assert_eq!(next_node_row(&rows, 5), None);
        assert_eq!(prev_node_row(&rows, 6), Some(5));
        assert_eq!(prev_node_row(&rows, 5), Some(3));
        assert_eq!(prev_node_row(&rows, 0), None);
    }

    #[test]
    fn test_header_title_edit_and_nav_body() {
        let en = en();
        assert_eq!(
            header_title_edit_start_col("  Feature: My feat", en),
            Some(11)
        );
        assert_eq!(header_title_edit_start_col("Scenario: S", en), Some(10));
        assert_eq!(
            header_title_edit_start_col("  Scenario Outline: SO", en),
            Some(20)
        );
        assert_eq!(header_title_edit_start_col("  Examples:", en), Some(11));
        assert_eq!(header_title_edit_start_col("  Background: B", en), None);
        assert_eq!(nav_body_char_range("  Feature: X", en), Some(11..12));
        assert_eq!(line_body_edit_min_col("  When x", en), Some(7));
    }

    #[test]
    fn test_step_edit_start_col() {
        let en = en();
        assert_eq!(step_edit_start_col("  Given I log in", en), Some(8));
        assert_eq!(step_edit_start_col("When x", en), Some(5));
        assert_eq!(step_edit_start_col("Feature: x", en), None);
    }

    #[test]
    fn test_fast_nav_and_narrative_match_full_scan() {
        let buf = EditorBuffer::from_string(
            "Feature: Fast\n  Narrative line 1\n  Narrative line 2\n  Background:\n    Given bg\n  Scenario: S1\n    Given a\n    When b\n  Scenario: S2\n    Then c\n"
                .to_string(),
        );
        let flags = feature_narrative_row_flags(&buf);
        for (row, &expected) in flags.iter().enumerate() {
            assert_eq!(
                is_feature_narrative_row(&buf, row),
                expected,
                "narrative mismatch at row {row}"
            );
        }
        let all_nav = bdd_editor_nav_rows(&buf);
        let empty = std::collections::HashSet::new();
        for row in 0..buf.line_count() {
            assert_eq!(
                next_bdd_editor_nav_row(&buf, row, &empty),
                next_node_row(&all_nav, row),
                "next nav mismatch at row {row}"
            );
            assert_eq!(
                prev_bdd_editor_nav_row(&buf, row, &empty),
                prev_node_row(&all_nav, row),
                "prev nav mismatch at row {row}"
            );
        }
    }

    #[test]
    fn test_scenario_helpers_detect_owner_and_steps() {
        let buf = EditorBuffer::from_string(
            "Feature: A\n  Scenario: S\n    Given one\n    And two\n  Scenario: T\n".to_string(),
        );
        assert_eq!(scenario_header_for_row(&buf, 1), Some(1));
        assert_eq!(scenario_header_for_row(&buf, 2), Some(1));
        assert_eq!(scenario_step_rows(&buf, 1), vec![2, 3]);
        assert_eq!(scenario_content_rows(&buf, 1), vec![2, 3]);
    }

    #[test]
    fn test_insert_step_above_and_below_preserve_indent() {
        let mut buf = EditorBuffer::from_string(
            "Feature: A\n  Scenario: S\n    Given one\n    Then two\n".to_string(),
        );
        let below = insert_step_below(&mut buf, 2);
        assert_eq!(below, Some(3));
        assert_eq!(buf.line(3), "    Given ");

        let above = insert_step_above(&mut buf, 4);
        assert_eq!(above, Some(4));
        assert_eq!(buf.line(4), "    Given ");
    }

    #[test]
    fn test_insert_scenario_after_current_adds_header_after_block() {
        let mut buf = EditorBuffer::from_string(
            "Feature: A\n  Scenario: S\n    Given one\n    Then two\n".to_string(),
        );
        let row = insert_scenario_after_current(&mut buf, 2);
        assert_eq!(row, Some(4));
        assert_eq!(buf.line(4), "  Scenario: ");
    }

    #[test]
    fn test_delete_step_removes_attached_doc_string_block() {
        let mut buf = EditorBuffer::from_string(
            "Feature: A\n  Scenario: S\n    Given one\n      \"\"\"\n      body\n      \"\"\"\n    Then two\n"
                .to_string(),
        );
        let row = delete_step(&mut buf, 2);
        assert_eq!(row, Some(1));
        assert_eq!(buf.line(2), "    Then two");
    }

    #[test]
    fn test_delete_scenario_block_removes_examples_and_steps() {
        let mut buf = EditorBuffer::from_string(
            "Feature: A\n Scenario: S\n    Given one\n    Then two\n  Scenario: T\n    When next\n"
                .to_string(),
        );
        let row = delete_scenario_block(&mut buf, 1);
        assert_eq!(row, Some(0));
        assert_eq!(buf.line(1), "  Scenario: T");
    }

    #[test]
    fn test_swap_step_moves_full_block() {
        let mut buf = EditorBuffer::from_string(
            "Feature: A\n  Scenario: S\n    Given one\n      | a |\n    Then two\n".to_string(),
        );
        let down = swap_step_with_next(&mut buf, 2);
        assert_eq!(down, Some(3));
        assert_eq!(buf.line(2), "    Then two");
        assert_eq!(buf.line(3), "    Given one");
        assert_eq!(buf.line(4), "      | a |");

        let up = swap_step_with_prev(&mut buf, 3);
        assert_eq!(up, Some(2));
        assert_eq!(buf.line(2), "    Given one");
        assert_eq!(buf.line(3), "      | a |");
        assert_eq!(buf.line(4), "    Then two");
    }

    #[test]
    fn test_gherkin_tags_rule_examples_tables_and_docstrings_are_navigable_and_editable() {
        let buf = EditorBuffer::from_string(
            "@smoke\nFeature: Auth\n  Rule: Rate limits\n    Scenario Outline: Login\n      Given payload\n      \"\"\"\n      {\"ok\":true}\n      \"\"\"\n      Examples:\n        | user |\n        | ada  |\n"
                .to_string(),
        );
        let nav = bdd_editor_nav_rows(&buf);
        assert!(nav.contains(&0), "@tag line should be navigable: {nav:?}");
        assert!(nav.contains(&2), "Rule: line should be navigable: {nav:?}");
        assert!(nav.contains(&4), "step line should be navigable: {nav:?}");
        assert!(
            nav.contains(&5),
            "DocString fence should be navigable: {nav:?}"
        );
        assert!(nav.contains(&8), "Examples: should be navigable: {nav:?}");
        assert!(
            nav.contains(&9),
            "table header should be navigable: {nav:?}"
        );
        assert!(nav.contains(&10), "table row should be navigable: {nav:?}");

        let en = en();
        assert_eq!(line_body_edit_min_col("  @smoke", en), Some(2));
        assert_eq!(line_body_edit_min_col("    | user |", en), Some(4));
        assert_eq!(line_body_edit_min_col("    \"\"\"", en), Some(4));
        assert_eq!(header_title_edit_start_col("  Rule: Limits", en), Some(8));
    }
}
