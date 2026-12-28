//! Foldable evidence in the Explore pane. Each header is one keyboard and mouse target.
use super::*;
use crate::i18n::t;
use crate::run_timeline::{Item, Row, Timeline, command, exit_code, failed_check, section_label};
use teshi_core::evidence::RunnerSection;

pub(super) fn render(
    lines: &mut Vec<Line<'static>>,
    app: &App,
    tab: crate::app::RunDetailTab,
    width: u16,
) -> DetailContent {
    let mut content = DetailContent::default();
    let Some(detail) = app.current_detail() else {
        return content;
    };
    let timeline = &detail.timeline;
    let items = app.timeline_items(tab);
    let failure = items
        .iter()
        .position(|item| matches!(item.row, Row::Custom(i) if timeline.failed(i)));
    let first_card = items.iter().position(|item| item.part.is_some());
    let show_reason = failure.or(first_card);
    for (index, item) in items.iter().enumerate() {
        let start = lines.len();
        let selected = index == app.explore_details_selection;
        if selected {
            content.selected_line = Some(start);
        }
        if let Row::Custom(root) = item.row {
            if let Some(section) = item.section(timeline) {
                section_rows(lines, timeline, item, section, width);
            } else {
                card_header(lines, timeline, root, item.expanded, width);
                if Some(index) == show_reason
                    && matches!(detail.status, RunStatus::Blocked | RunStatus::Failed)
                    && !timeline
                        .members(root)
                        .any(|i| timeline.records[i].sections.iter().any(failed_check))
                {
                    push_case_message(lines, detail, width);
                }
            }
            if selected {
                lines[start].style = Style::default()
                    .bg(theme::TAB_ACTIVE_BG)
                    .add_modifier(Modifier::BOLD);
                lines[start] = pad_detail_line(std::mem::take(&mut lines[start]), width);
            }
        } else {
            let view = item.row.view(detail);
            let (mark, color) = if view.failed {
                ("✗", theme::ERROR)
            } else {
                ("•", theme::FG)
            };
            let text = truncate_string_to_cols(&format!("{mark} {}", view.title), width);
            lines.push(select_detail_line(
                Line::styled(text, color),
                selected,
                width,
            ));
        }
        content.items.push(DetailItemRange {
            index,
            start,
            end: if item.part.is_some() {
                start + 1
            } else {
                lines.len()
            },
        });
    }
    content
}

fn card_header(
    lines: &mut Vec<Line<'static>>,
    timeline: &Timeline,
    root: usize,
    expanded: bool,
    width: u16,
) {
    let item = &timeline.records[root];
    let cli = item.kind == "cli";
    let failed = timeline.failed(root);
    let text = if let Some(cmd) = command(item) {
        format!("$ {}", cmd.replace(['\n', '\r', '\t'], " "))
    } else {
        item.title.clone()
    };
    let mut spans = vec![Span::styled(
        if expanded { "▾ " } else { "▸ " },
        theme::MUTED,
    )];
    if failed {
        spans.push(Span::styled("✗ ", theme::ERROR));
    } else if item.status.as_deref() == Some("passed") {
        spans.push(Span::styled("✓ ", theme::SUCCESS));
    }
    spans.push(Span::styled(
        truncate_ellipsis(&text, width.saturating_sub(4) as usize),
        theme::FG,
    ));
    lines.push(Line::from(spans));
    if !expanded {
        return;
    }

    let exit = cli
        .then(|| item.sections.iter().find_map(exit_code))
        .flatten();
    let mut meta = Vec::new();
    if let Some(code) = exit {
        meta.push(format!("{} {code}", t("evidence.exit")));
    }
    if let Some(ms) = item.duration_ms {
        meta.push(format_elapsed(Some(ms)));
    }
    if let Some(summary) = &item.summary {
        meta.push(summary.clone());
    }
    if !meta.is_empty() {
        lines.push(Line::styled(
            format!("  {}", meta.join(" · ")),
            theme::muted(),
        ));
    }
}

fn section_rows(
    lines: &mut Vec<Line<'static>>,
    timeline: &Timeline,
    item: &Item,
    section: &RunnerSection,
    width: u16,
) {
    let checks = if section.format == "assertions" {
        section.data.as_array()
    } else {
        None
    };
    let label = section_label(section);
    let mut hint = String::new();
    if let Some(checks) = checks {
        let passed = checks.iter().filter(|c| c["passed"] == true).count();
        hint = format!("{passed}/{} {}", checks.len(), t("explore.run.passed"));
    } else {
        if section.format == "json" {
            hint.push_str("JSON");
        }
        if let Some(bytes) = section
            .source
            .as_ref()
            .and_then(|s| s.size_bytes)
            .or_else(|| section.data.as_str().map(|s| s.len() as u64))
        {
            if !hint.is_empty() {
                hint.push_str(" · ");
            }
            hint.push_str(&if bytes == 0 {
                t("evidence.empty").to_owned()
            } else {
                human_bytes(bytes)
            });
        }
    }
    let color = if failed_check(section)
        || (section.format == "metric" && section.data["passed"] == false)
    {
        theme::ERROR
    } else {
        theme::FG
    };
    let caret = if item.expanded { "▾" } else { "▸" };
    lines.push(detail_line_with_right(
        vec![Span::styled(format!("  {caret} {label}"), color)],
        Span::styled(hint, theme::muted()),
        width,
    ));
    if !item.expanded {
        return;
    }
    if let Some(checks) = checks {
        for passed in [false, true] {
            for check in checks.iter().filter(|check| check["passed"] == passed) {
                let name = check["name"].as_str().unwrap_or_default();
                if passed {
                    lines.push(Line::from(vec![
                        Span::styled("    ✓ ", theme::SUCCESS),
                        Span::raw(name.to_owned()),
                    ]));
                    continue;
                }
                lines.push(Line::styled(format!("    ✗ {name}"), theme::ERROR));
                for (field, label) in [
                    ("expected", "evidence.expected"),
                    ("actual", "evidence.actual"),
                    ("value", "evidence.value"),
                ] {
                    if let Some(value) = check.get(field) {
                        let color = if field == "actual" {
                            theme::ERROR
                        } else {
                            theme::FG
                        };
                        lines.push(Line::from(vec![
                            Span::styled(format!("      {}  ", t(label)), theme::muted()),
                            Span::styled(
                                truncate_ellipsis(
                                    &value.to_string(),
                                    width.saturating_sub(14) as usize,
                                ),
                                color,
                            ),
                        ]));
                    }
                }
            }
        }
    } else if let Some(preview) = item.part.and_then(|part| timeline.preview(part)) {
        let mut body = preview.text.lines();
        for text in body.by_ref().take(12) {
            let mut line = if preview.json {
                crate::json_highlight::line(text, 0, width as usize)
            } else {
                Line::raw(truncate_ellipsis(text, width.saturating_sub(4) as usize))
            };
            line.spans.insert(0, Span::styled("  │ ", theme::BORDER));
            lines.push(line);
        }
        if body.next().is_some() {
            lines.push(Line::styled(
                format!("    …  {}", t("explore.run.inspect")),
                theme::muted(),
            ));
        }
    }
}
