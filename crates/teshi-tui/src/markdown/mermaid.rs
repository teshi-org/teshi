//! Offline, display-only Mermaid rendering for fenced Markdown.

use mermaid_text::{
    RenderOptions,
    detect::DiagramKind,
    parser,
    sequence::{AutonumberState, NoteAnchor, SequenceDiagram},
};
use unicode_width::UnicodeWidthStr;

use super::CODE_LEFT_PAD;

// Layout and edge routing run on the UI thread, including for model output.
// Limit the input before parsing and the expanded graph before routing.
const MAX_BYTES: usize = 8192;
const MAX_STATEMENTS: usize = 128;
const MAX_NODES: usize = 64;
const MAX_EDGES: usize = 128;
const MAX_SEQ_PARTICIPANTS: usize = 32;
const MAX_SEQ_MESSAGE_WIDTH: usize = 256;
const MAX_SEQ_CANVAS_AREA: usize = 65_536;

// Mirror mermaid-text 0.58 sequence layout constants to bound allocations
// before calling its renderer, which allocates the full canvas before checking max_width.
const SEQ_BOX_PAD: usize = 2;
const SEQ_BOX_HEIGHT: usize = 3;
const SEQ_MIN_GAP: usize = 2;
const SEQ_LABEL_PADDING: usize = 2;
const SEQ_EVENT_ROW_H: usize = 2;
const SEQ_SELF_MSG_ROW_H: usize = 4;
const SEQ_ACTIVATION_BAR_WIDTH: usize = 2;

/// Returns whole terminal rows or leaves the fence as source if it cannot fit.
pub(super) fn render(source: &str, width: usize) -> Option<Vec<String>> {
    if source.len() > MAX_BYTES || source.split(['\n', ';']).count() > MAX_STATEMENTS {
        return None;
    }
    let max_width = match width {
        0 => None,
        w if w <= CODE_LEFT_PAD.width() => return None,
        w => Some(w - CODE_LEFT_PAD.width()),
    };
    let options = RenderOptions {
        max_width,
        max_width_strict: true,
        ..Default::default()
    };

    // A malformed diagram must not terminate a terminal session. Normal parse
    // failures and width overflow already come back as renderer errors.
    let drawing = std::panic::catch_unwind(|| {
        check_layout(source, max_width)?;
        mermaid_text::render_with_options(source, &options).ok()
    })
    .ok()??;
    if drawing.trim().is_empty() {
        return None;
    }
    Some(
        drawing
            .lines()
            .map(|row| row.trim_end().to_owned())
            .collect(),
    )
}

// Some families can request large canvases with very little source text.
// Inspect those models before invoking the renderer's width compaction pass.
fn check_layout(source: &str, max_width: Option<usize>) -> Option<()> {
    match mermaid_text::detect::detect(source).ok()? {
        kind @ (DiagramKind::Flowchart | DiagramKind::State) => {
            let graph = if kind == DiagramKind::Flowchart {
                // Grouped endpoints expand to a Cartesian product during parsing.
                if source.matches('&').count() > MAX_NODES {
                    return None;
                }
                let graph = parser::parse(source).ok()?;
                // Incomplete edges and shapes can parse as literal node IDs.
                if graph.nodes.iter().any(|node| {
                    node.id.contains(char::is_whitespace) || node.id.contains(['[', '(', '{', '>'])
                }) {
                    return None;
                }
                graph
            } else {
                parser::state::parse(source).ok()?
            };
            if graph.nodes.len() > MAX_NODES || graph.edges.len() > MAX_EDGES {
                return None;
            }
            // Subgraph lookup is recursive by ID. Duplicate IDs can form cycles.
            let mut ids = std::collections::HashSet::new();
            graph
                .subgraphs
                .iter()
                .all(|group| ids.insert(&group.id))
                .then_some(())
        }
        DiagramKind::Sequence => {
            let diag = parser::sequence::parse(source).ok()?;
            check_sequence_layout(&diag, max_width)
        }
        DiagramKind::Packet => {
            let packet = parser::packet::parse(source).ok()?;
            packet
                .fields
                .iter()
                .all(|field| field.end_bit < 4096)
                .then_some(())
        }
        DiagramKind::BlockDiagram => {
            let grid = parser::block_diagram::parse(source).ok()?;
            (grid.columns <= MAX_NODES
                && grid.blocks.len() <= MAX_NODES
                && grid
                    .blocks
                    .iter()
                    .all(|block| block.col_span <= grid.columns))
            .then_some(())
        }
        _ => Some(()),
    }
}

fn check_sequence_layout(diag: &SequenceDiagram, max_width: Option<usize>) -> Option<()> {
    let n = diag.participants.len();
    if n == 0 {
        return Some(());
    }
    if n > MAX_SEQ_PARTICIPANTS {
        return None;
    }

    let label_widths = sequence_label_widths(diag)?;
    if label_widths.iter().any(|&w| w > MAX_SEQ_MESSAGE_WIDTH) {
        return None;
    }

    let lane_widths = sequence_lane_widths(diag)?;
    let box_widths: Vec<usize> = diag
        .participants
        .iter()
        .map(|p| {
            p.label
                .width()
                .checked_add(2 * SEQ_BOX_PAD + 2)
                .map(|w| w.max(8))
        })
        .collect::<Option<_>>()?;

    let mut gap_mins = vec![SEQ_MIN_GAP; n.saturating_sub(1)];
    for (msg, &label_w) in diag.messages.iter().zip(&label_widths) {
        let (Some(si), Some(ti)) = (
            diag.participant_index(&msg.from),
            diag.participant_index(&msg.to),
        ) else {
            continue;
        };
        if si == ti {
            continue;
        }
        let lo = si.min(ti);
        let hi = si.max(ti);
        let spans = hi - lo;
        let label_need = label_w.checked_add(SEQ_LABEL_PADDING)?;
        // With activations, mermaid-text reserves the full label width in every spanned gap.
        let per_gap = if diag.activations.is_empty() {
            label_need.div_ceil(spans)
        } else {
            label_need
        };
        for slot in &mut gap_mins[lo..hi] {
            *slot = (*slot).max(per_gap);
        }
    }

    let mut centers = Vec::with_capacity(n);
    centers.push(box_widths[0] / 2 + 1);
    for i in 1..n {
        let next = centers[i - 1]
            .checked_add(box_widths[i - 1] / 2)?
            .checked_add(gap_mins[i - 1])?
            .checked_add(box_widths[i] / 2)?
            .checked_add(lane_widths[i - 1])?;
        centers.push(next);
    }

    // Header and footer participant boxes always draw up to this column.
    let last_box_width = centers[n - 1]
        .saturating_sub(box_widths[n - 1] / 2)
        .checked_add(box_widths[n - 1])?;
    if max_width.is_some_and(|budget| last_box_width > budget) {
        return None;
    }

    let num_messages = diag.messages.len();
    let body_rows = if num_messages == 0 {
        2
    } else {
        let self_msg_count = diag.messages.iter().filter(|m| m.from == m.to).count();
        let regular_count = num_messages - self_msg_count;
        1usize
            .checked_add(regular_count.checked_mul(SEQ_EVENT_ROW_H)?)?
            .checked_add(self_msg_count.checked_mul(SEQ_SELF_MSG_ROW_H)?)?
    };

    let mut note_rows = 0usize;
    let mut note_required_width = 0usize;
    for note in &diag.notes {
        let budget = sequence_note_budget(&note.anchor, &centers, diag);
        let (line_count, text_w) = wrapped_note_metrics(&note.text, budget);
        note_rows = note_rows.checked_add(line_count.max(1).checked_add(3)?)?;
        if let Some(right) =
            sequence_note_right(&note.anchor, &centers, diag, text_w, &lane_widths)?
        {
            note_required_width = note_required_width.max(right.checked_add(2)?);
        }
    }

    let mut block_rows = 0usize;
    for block in &diag.blocks {
        let extra = block.branches.len().saturating_sub(1).checked_mul(2)?;
        block_rows = block_rows.checked_add(4usize.checked_add(extra)?)?;
    }

    let group_frame_rows = usize::from(!diag.participant_groups.is_empty());
    let canvas_height = group_frame_rows
        .checked_mul(2)?
        .checked_add(SEQ_BOX_HEIGHT * 2)?
        .checked_add(body_rows)?
        .checked_add(note_rows)?
        .checked_add(block_rows)?;

    let self_msg_extra = diag
        .messages
        .iter()
        .zip(&label_widths)
        .filter(|(m, _)| {
            diag.participant_index(&m.from) == diag.participant_index(&m.to)
                && diag.participant_index(&m.from) == Some(n - 1)
        })
        .map(|(_, &label_w)| label_w.saturating_add(6))
        .max()
        .unwrap_or(0);
    let participant_width = centers[n - 1]
        .checked_add(box_widths[n - 1] / 2)?
        .checked_add(2)?
        .checked_add(self_msg_extra)?
        .checked_add(lane_widths[n - 1])?;
    let canvas_width = participant_width.max(note_required_width);

    let area = canvas_width.checked_mul(canvas_height)?;
    (area <= MAX_SEQ_CANVAS_AREA).then_some(())
}

fn sequence_label_widths(diag: &SequenceDiagram) -> Option<Vec<usize>> {
    let mut state = AutonumberState::Off;
    let mut cursor = 0;
    diag.messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            while cursor < diag.autonumber_changes.len()
                && diag.autonumber_changes[cursor].at_message <= index
            {
                state = diag.autonumber_changes[cursor].state;
                cursor += 1;
            }
            match state {
                AutonumberState::Off => Some(message.text.width()),
                AutonumberState::On { next_value } => {
                    state = AutonumberState::On {
                        next_value: next_value.saturating_add(1),
                    };
                    let digits = next_value.checked_ilog10().unwrap_or(0) as usize + 1;
                    if message.text.is_empty() {
                        digits.checked_add(2)
                    } else {
                        digits.checked_add(3)?.checked_add(message.text.width())
                    }
                }
            }
        })
        .collect()
}

fn sequence_lane_widths(diag: &SequenceDiagram) -> Option<Vec<usize>> {
    let mut widths = vec![0; diag.participants.len()];
    for (index, act) in diag.activations.iter().enumerate() {
        let depth = diag
            .activations
            .iter()
            .enumerate()
            .filter(|&(other_index, other)| {
                other_index != index
                    && other.participant == act.participant
                    && other.start_message <= act.start_message
                    && other.end_message >= act.end_message
                    && ((other.start_message, other.end_message)
                        != (act.start_message, act.end_message)
                        || other_index > index)
            })
            .count();
        if let Some(pi) = diag.participant_index(&act.participant) {
            let lane_w = depth
                .checked_mul(SEQ_ACTIVATION_BAR_WIDTH + 1)?
                .checked_add(SEQ_ACTIVATION_BAR_WIDTH)?;
            widths[pi] = widths[pi].max(lane_w);
        }
    }
    Some(widths)
}

fn sequence_note_budget(anchor: &NoteAnchor, centers: &[usize], diag: &SequenceDiagram) -> usize {
    const RIGHT_OF_BUDGET: usize = 30;
    const OVER_SINGLE_BUDGET: usize = 40;
    const BOX_OVERHEAD: usize = 4;

    match anchor {
        NoteAnchor::LeftOf(id) => {
            let Some(i) = diag.participant_index(id) else {
                return OVER_SINGLE_BUDGET;
            };
            centers[i].saturating_sub(2).saturating_sub(BOX_OVERHEAD)
        }
        NoteAnchor::RightOf(_) => RIGHT_OF_BUDGET,
        NoteAnchor::Over(_) => OVER_SINGLE_BUDGET,
        NoteAnchor::OverPair(a, b) => {
            let (Some(i), Some(j)) = (diag.participant_index(a), diag.participant_index(b)) else {
                return OVER_SINGLE_BUDGET;
            };
            let (lo, hi) = if i <= j { (i, j) } else { (j, i) };
            let span_w = centers[hi].saturating_sub(centers[lo]) + 1;
            span_w.saturating_sub(BOX_OVERHEAD).max(OVER_SINGLE_BUDGET)
        }
    }
}

fn wrapped_note_metrics(text: &str, budget: usize) -> (usize, usize) {
    if budget == 0 {
        let lines = text.lines().count().max(1);
        let max_w = text.lines().map(UnicodeWidthStr::width).max().unwrap_or(0);
        return (lines, max_w);
    }

    let mut line_count = 0usize;
    let mut max_w = 0usize;
    for segment in text.split('\n') {
        let seg_w = segment.width();
        if seg_w <= budget {
            line_count += 1;
            max_w = max_w.max(seg_w);
            continue;
        }
        let mut current_w = 0usize;
        let mut first_word = true;
        for word in segment.split_ascii_whitespace() {
            let w = word.width();
            if first_word {
                line_count += 1;
                current_w = w;
                first_word = false;
            } else if current_w + 1 + w <= budget {
                current_w += 1 + w;
            } else {
                line_count += 1;
                current_w = w;
            }
            max_w = max_w.max(current_w);
        }
        if first_word {
            line_count += 1;
            max_w = max_w.max(seg_w);
        }
    }
    (line_count.max(1), max_w)
}

fn sequence_note_right(
    anchor: &NoteAnchor,
    centers: &[usize],
    diag: &SequenceDiagram,
    text_w: usize,
    lane_widths: &[usize],
) -> Option<Option<usize>> {
    let box_w = text_w.checked_add(4)?;
    let right = match anchor {
        NoteAnchor::LeftOf(id) => {
            let Some(i) = diag.participant_index(id) else {
                return Some(None);
            };
            centers[i].saturating_sub(2)
        }
        NoteAnchor::RightOf(id) => {
            let Some(i) = diag.participant_index(id) else {
                return Some(None);
            };
            let left = centers[i].checked_add(lane_widths[i])?.checked_add(2)?;
            left.checked_add(box_w - 1)?
        }
        NoteAnchor::Over(id) => {
            let Some(i) = diag.participant_index(id) else {
                return Some(None);
            };
            let left = centers[i].saturating_sub(box_w / 2);
            left.checked_add(box_w - 1)?
        }
        NoteAnchor::OverPair(a, b) => {
            let (Some(i), Some(j)) = (diag.participant_index(a), diag.participant_index(b)) else {
                return Some(None);
            };
            let (lo, hi) = if i <= j { (i, j) } else { (j, i) };
            let span_w = centers[hi].saturating_sub(centers[lo]) + 1;
            let needed_w = box_w.max(span_w.checked_add(2)?);
            let centre = centers[lo].checked_add(centers[hi])? / 2;
            let left = centre.saturating_sub(needed_w / 2);
            left.checked_add(needed_w - 1)?
        }
    };
    Some(Some(right))
}

#[cfg(test)]
mod tests {
    use crate::markdown::{
        code_block_source, render_markdown, render_markdown_selection, render_markdown_width,
        render_markdown_width_with_code_blocks,
    };

    #[test]
    fn mermaid_preserves_source_and_following_copy_rows() {
        let source = "flowchart LR\n    A[开始] -->|ok| B[Finish]";
        let text = format!("~~~Mermaid title\n{source}\n~~~\n\n```sh\necho ok\n```");
        let (lines, blocks) = render_markdown_width_with_code_blocks(&text, 56);
        let drawing = lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            drawing.contains("│ 开始 │") && drawing.contains("│ Finish │"),
            "{drawing}"
        );
        assert!(drawing.contains("ok") && !drawing.contains("flowchart"));
        assert_eq!(blocks.len(), 2);
        assert!(blocks.iter().all(|b| b.copy_label));
        assert_eq!(blocks[0].source, source);
        assert_eq!(lines[blocks[1].line].to_string().trim(), "sh");
        assert_eq!(code_block_source(&text, 0).as_deref(), Some(source));
        assert_eq!(code_block_source(&text, 1).as_deref(), Some("echo ok"));
    }

    #[test]
    fn mermaid_selection_respects_quote_padding_and_narrow_widths() {
        let text = "> ```mermaid\n> sequenceDiagram\n> Alice->>Bob: Hello\n> ```";
        for width in [18, 56] {
            let lines = render_markdown_width(text, width);
            let selected = render_markdown_selection(text, width);
            assert_eq!(lines.len(), selected.len());
            for (line, selection) in lines.iter().zip(&selected) {
                assert_eq!(
                    line.to_string().trim_end(),
                    selection.to_string().trim_end()
                );
            }
            assert_eq!(
                lines[1].to_string().contains("sequenceDiagram"),
                width == 18
            );
            if width == 56 {
                assert!(lines.iter().all(|line| line.width() == 56));
                assert!(lines.iter().any(|line| line.to_string().contains("Hello")));
            }
        }
    }

    #[test]
    fn mermaid_renders_closed_crlf_fence_at_natural_width() {
        let lines = render_markdown("```mermaid\r\ngraph LR; A --> B\r\n```\r\nAfter");
        assert!(lines.iter().any(|line| line.to_string().contains("│ A │")));
        assert_eq!(lines.last().unwrap().to_string(), "After");
    }

    #[test]
    fn mermaid_limits_expanded_graphs_even_on_a_single_line() {
        let chain = (0..=super::MAX_NODES)
            .map(|i| format!("N{i}"))
            .collect::<Vec<_>>()
            .join("-->");
        assert!(super::render(&format!("graph LR; {chain}"), 0).is_none());
    }

    #[test]
    fn mermaid_falls_back_to_source() {
        for source in [
            "unknownDiagram\nA --> B",
            "graph INVALID\nA --> B",
            "flowchart LR\nA -->",
            "graph TD\nsubgraph group\nsubgraph group\nA\nend\nend",
            "block-beta\ncolumns 999999999\nA",
            "packet-beta\n0-999999999: \"Large\"",
            &format!("graph LR\nA[{}]", "x".repeat(super::MAX_BYTES)),
        ] {
            let text = format!("```mermaid\n{source}\n```");
            let lines = render_markdown(&text);
            let body = lines[1..lines.len() - 1]
                .iter()
                .map(|line| line.spans[1].content.as_ref())
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(body, source);
        }
        for fence in [
            "```mermaid\ngraph LR; A --> B",
            "```text\ngraph LR; A --> B\n```",
        ] {
            assert_eq!(
                render_markdown(fence)[1].to_string().trim(),
                "graph LR; A --> B"
            );
        }
    }

    #[test]
    fn mermaid_limits_sequence_participants_messages_and_canvas_area() {
        // Too many participants even with short messages.
        let mut too_many_participants = String::from("sequenceDiagram\n");
        for i in 0..=super::MAX_SEQ_PARTICIPANTS {
            too_many_participants.push_str(&format!("participant P{i}\n"));
        }
        assert!(super::render(&too_many_participants, 0).is_none());

        // Message label wider than limit.
        let long_msg = format!(
            "sequenceDiagram\nA->>B: {}",
            "x".repeat(super::MAX_SEQ_MESSAGE_WIDTH + 1)
        );
        assert!(super::render(&long_msg, 0).is_none());

        // Autonumber prefix pushes a borderline message over the width limit.
        let autonumbered_long_msg = format!(
            "sequenceDiagram\nautonumber 1000\nA->>B: {}",
            "x".repeat(super::MAX_SEQ_MESSAGE_WIDTH - 4)
        );
        assert!(super::render(&autonumbered_long_msg, 0).is_none());

        // Within participant and message limits, but activation repeats the full
        // label width across every spanned gap, overflowing MAX_SEQ_CANVAS_AREA.
        let mut activation_amplified = String::from("sequenceDiagram\n");
        for i in 0..super::MAX_SEQ_PARTICIPANTS {
            activation_amplified.push_str(&format!("participant P{i}\n"));
        }
        activation_amplified.push_str(&format!(
            "P0->>+P{}: {}\n",
            super::MAX_SEQ_PARTICIPANTS - 1,
            "x".repeat(super::MAX_SEQ_MESSAGE_WIDTH)
        ));
        assert!(super::render(&activation_amplified, 0).is_none());

        // Wide activated diagram combined with a tall <br> note overflows area.
        let mut tall_and_wide = String::from("sequenceDiagram\n");
        for i in 0..20 {
            tall_and_wide.push_str(&format!("participant P{i}\n"));
        }
        tall_and_wide.push_str(&format!(
            "P0->>+P19: {}\nnote over P0: {}\n",
            "x".repeat(200),
            vec!["a"; 100].join("<br>")
        ));
        assert!(super::render(&tall_and_wide, 0).is_none());

        // Diagram exceeding a tight width budget is rejected before rendering.
        let wide_for_budget = "sequenceDiagram\nA->>B: This message is too wide for 20 cols";
        assert!(super::check_layout(wide_for_budget, Some(20)).is_none());
        assert!(super::render(wide_for_budget, 22).is_none());
    }

    #[test]
    fn mermaid_renders_normal_sequence_with_activation_autonumber_and_note() {
        let source = "\
sequenceDiagram
autonumber
participant A as Alice
participant B as Bob
A->>+B: Request
note right of B: Work
B-->>-A: Reply";
        let natural = super::render(source, 0).expect("valid sequence should render");
        let joined = natural.join("\n");
        assert!(joined.contains("[1] Request"), "{joined}");
        assert!(joined.contains("[2] Reply"), "{joined}");
        assert!(joined.contains("Work"), "{joined}");

        // Tightest width that actually fits must not be falsely rejected.
        let exact_width = natural
            .iter()
            .map(|row| unicode_width::UnicodeWidthStr::width(row.as_str()))
            .max()
            .unwrap()
            + super::CODE_LEFT_PAD.len();
        assert!(super::render(source, exact_width).is_some());
    }
}
