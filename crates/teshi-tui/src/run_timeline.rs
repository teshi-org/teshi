//! Preserve arrival order without duplicating HTTP bodies, logs or attachments.
use crate::app::{App, CaseDetail, RunDetailTab};
use crate::i18n::t;
use std::collections::HashMap;
use teshi_core::evidence::RunnerSection;
use teshi_core::evidence::{Evidence, RunnerEvidence, visible_on_step};

#[derive(Debug, Clone, Default)]
pub(crate) struct Timeline {
    pub run_id: Option<String>,
    pub records: Vec<RunnerEvidence>,
    pub cards: Cards,
    pub order: Vec<Row>,
}

#[derive(Debug, Clone)]
pub(crate) enum Row {
    Http(usize),
    Metric(usize),
    Log(usize),
    Artifact(usize),
    Capture(usize, Option<String>),
    Custom(usize),
}

impl Timeline {
    pub fn push(&mut self, item: RunnerEvidence) {
        self.cards.links.take();
        self.order.push(Row::Custom(self.records.len()));
        self.records.push(item);
    }

    /// Keep references aligned with the live log ring when a batch displaces older rows.
    pub fn logs(&mut self, evicted: usize, start: usize, count: usize) {
        if evicted > 0 {
            self.order.retain_mut(|row| match row {
                Row::Log(i) if *i < evicted => false,
                Row::Log(i) => {
                    *i -= evicted;
                    true
                }
                _ => true,
            });
        }
        self.order.extend((start..start + count).map(Row::Log));
    }
}

impl Row {
    fn step<'a>(&'a self, d: &'a CaseDetail) -> Option<&'a str> {
        match *self {
            Self::Http(i) => d.exchanges[i].step_id.as_deref(),
            Self::Metric(i) => d.metrics[i].step_id.as_deref(),
            Self::Log(i) => d.logs[i].step_id.as_deref(),
            Self::Artifact(i) => d.attachments[i].step_id.as_deref(),
            Self::Capture(_, ref step) => step.as_deref(),
            Self::Custom(i) => d.timeline.records[i].step_id.as_deref(),
        }
    }

    pub fn view<'a>(&'a self, d: &'a CaseDetail) -> Evidence<'a> {
        match *self {
            Self::Http(i) => Evidence::http(&d.exchanges[i]),
            Self::Metric(i) => Evidence::metric(&d.metrics[i]),
            Self::Log(i) => {
                let mut view = Evidence::log(self.step(d), &d.logs[i].message);
                view.title = format!(
                    "Log · {}",
                    d.logs[i].message.lines().next().unwrap_or_default()
                );
                view
            }
            Self::Artifact(i) => {
                let file = &d.attachments[i];
                Evidence::attachment(
                    self.step(d),
                    &format!("{} · {}", file.kind, file.path),
                    &file.path,
                )
            }
            Self::Capture(i, _) => {
                let shot = &d.screenshots[i];
                Evidence::attachment(
                    self.step(d),
                    &format!("Screenshot · {}", shot.file),
                    &shot.file,
                )
            }
            Self::Custom(i) => Evidence::custom(&d.timeline.records[i]),
        }
    }
}

impl App {
    pub(crate) fn timeline_rows(
        &self,
        tab: RunDetailTab,
    ) -> impl Iterator<Item = (&CaseDetail, &Row)> {
        let detail = self.current_detail();
        let step = detail
            .and_then(|d| self.current_run_step(d))
            .map(|s| s.step_id.as_str());
        detail.into_iter().flat_map(move |d| {
            d.timeline
                .order
                .iter()
                .filter(move |r| {
                    let visible = match r {
                        Row::Custom(i) => d.timeline.visible(*i, step),
                        _ => visible_on_step(r.step(d), step),
                    };
                    visible
                        && match (tab, r) {
                            (RunDetailTab::All, _) => true,
                            (RunDetailTab::Custom(k), Row::Custom(i)) => d
                                .timeline
                                .records
                                .get(k)
                                .is_some_and(|kind| d.timeline.records[*i].kind == kind.kind),
                            _ => false,
                        }
                })
                .map(move |r| (d, r))
        })
    }

    pub(crate) fn add_timeline_tabs(&self, tabs: &mut Vec<RunDetailTab>) {
        let Some(d) = self.current_detail() else {
            return;
        };
        if d.timeline.order.is_empty() {
            return;
        }
        let mut kinds = std::collections::HashSet::new();
        let step = self.current_run_step(d).map(|s| s.step_id.as_str());
        for (i, item) in d.timeline.records.iter().enumerate() {
            if d.timeline.visible(i, step) && kinds.insert(&item.kind) {
                tabs.push(RunDetailTab::Custom(i));
            }
        }
        if tabs.len() > 1 {
            if kinds.is_empty() {
                tabs.push(RunDetailTab::All);
            } else {
                tabs.insert(0, RunDetailTab::All);
            }
        }
    }

    /// Resolve to the first visible record of the failing kind, even when
    /// the failed item is a later occurrence of that kind.
    pub(crate) fn failed_evidence_tab(&self, tabs: &[RunDetailTab]) -> Option<RunDetailTab> {
        let d = self.current_detail()?;
        let selected = self.current_run_step(d).map(|step| step.step_id.as_str());
        let failed = d
            .timeline
            .records
            .iter()
            .enumerate()
            .find(|(i, _)| d.timeline.visible(*i, selected) && d.timeline.failed(*i))?
            .1;
        tabs.iter().copied().find(
            |tab| matches!(*tab,RunDetailTab::Custom(i) if d.timeline.records[i].kind==failed.kind),
        )
    }

    pub(crate) fn detail_tab_label(&self, tab: RunDetailTab) -> &str {
        if let RunDetailTab::Custom(i) = tab
            && let Some(item) = self
                .current_detail()
                .and_then(|d| d.timeline.records.get(i))
        {
            return match item.kind.as_str() {
                "cli" => t("evidence.cli"),
                "validation" => t("evidence.validation"),
                _ => &item.kind,
            };
        }
        tab.label()
    }
}

/// Each card and section keeps its own fold state while rows move on live updates.
#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub(crate) struct Part {
    pub record: usize,
    pub section: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub row: Row,
    pub part: Option<Part>,
    pub expanded: bool,
}

#[derive(Default, Debug, Clone)]
pub(crate) struct Cards {
    links: std::sync::OnceLock<Vec<Group>>,
    folds: HashMap<Part, bool>,
    previews: HashMap<Part, Preview>,
}

#[derive(Default, Debug, Clone)]
struct Group {
    linked: bool,
    children: Vec<usize>,
}

#[derive(Debug, Clone)]
pub(crate) struct Preview {
    pub text: String,
    pub json: bool,
}

impl Timeline {
    fn groups(&self) -> &[Group] {
        self.cards.links.get_or_init(|| {
            // Build from the complete snapshot so out-of-order checks work on replay too.
            // Duplicate ids are ambiguous, even when the records arrive on different steps.
            let mut ids = HashMap::new();
            let mut groups = vec![Group::default(); self.records.len()];
            for (index, item) in self.records.iter().enumerate() {
                ids.entry((&item.case_id, &item.id))
                    .and_modify(|target| *target = None)
                    .or_insert(Some(index));
            }
            for (index, item) in self.records.iter().enumerate() {
                if let Some(id) = &item.parent_id
                    && let Some(&Some(parent)) = ids.get(&(&item.case_id, id))
                    && self.records[parent].parent_id.is_none()
                {
                    groups[parent].children.push(index);
                    groups[index].linked = true;
                }
            }
            groups
        })
    }

    pub(crate) fn members(&self, root: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(root).chain(self.groups()[root].children.iter().copied())
    }

    fn visible(&self, index: usize, step: Option<&str>) -> bool {
        !self.groups()[index].linked
            && self
                .members(index)
                .any(|i| visible_on_step(self.records[i].step_id.as_deref(), step))
    }

    pub(crate) fn failed(&self, root: usize) -> bool {
        self.members(root).any(|i| self.records[i].failed())
    }

    pub(crate) fn preview(&self, part: Part) -> Option<&Preview> {
        self.cards.previews.get(&part)
    }

    fn card_items(&self, root: usize, open: bool, items: &mut Vec<Item>) {
        let row = Row::Custom(root);
        let part = Part {
            record: root,
            section: None,
        };
        let expanded = self.cards.folds.get(&part).copied().unwrap_or(open);
        items.push(Item {
            row: row.clone(),
            part: Some(part),
            expanded,
        });
        if !expanded {
            return;
        }
        let start = items.len();
        for record in self.members(root) {
            let evidence = &self.records[record];
            for (index, section) in evidence.sections.iter().enumerate() {
                if record == root && (is_command(evidence, section) || exit_only(evidence, section))
                {
                    continue;
                }
                let part = Part {
                    record,
                    section: Some(index),
                };
                let checks = section.format == "assertions" && section.source.is_none();
                let expanded = self.cards.folds.get(&part).copied().unwrap_or(checks);
                items.push(Item {
                    row: row.clone(),
                    part: Some(part),
                    expanded,
                });
            }
        }
        // Preserve runner order within each category and keep failures above long bodies.
        items[start..].sort_by_key(|item| {
            let section = item.section(self).expect("section item");
            match section.format.as_str() {
                "assertions" if failed_check(section) => 0,
                "assertions" => 1,
                "metric" if section.data["passed"] == false => 2,
                _ if section_key(section) == Some("evidence.stdout") => 3,
                _ if section_key(section) == Some("evidence.stderr") => 4,
                _ => 5,
            }
        });
    }
}

pub(crate) fn failed_check(section: &RunnerSection) -> bool {
    section.format == "assertions"
        && section
            .data
            .as_array()
            .is_some_and(|checks| checks.iter().any(|check| check["passed"] == false))
}

fn is_command(item: &RunnerEvidence, section: &RunnerSection) -> bool {
    item.kind == "cli"
        && section.source.is_none()
        && matches!(section.format.as_str(), "text" | "code")
        && section_key(section) == Some("evidence.command")
}

pub(crate) fn command(item: &RunnerEvidence) -> Option<&str> {
    item.sections
        .iter()
        .find(|s| is_command(item, s))
        .and_then(|s| s.data.as_str())
}

pub(crate) fn exit_code(section: &RunnerSection) -> Option<i64> {
    if section.format != "key_value" {
        return None;
    }
    section
        .data
        .get("exit_code")
        .or_else(|| section.data.get("exit"))?
        .as_i64()
}

fn exit_only(item: &RunnerEvidence, section: &RunnerSection) -> bool {
    item.kind == "cli"
        && exit_code(section).is_some()
        && section.data.as_object().is_some_and(|map| map.len() == 1)
}

pub(crate) fn section_label(section: &RunnerSection) -> &str {
    section_key(section).map(t).unwrap_or(&section.title)
}

fn section_key(section: &RunnerSection) -> Option<&'static str> {
    Some(match section.title.to_ascii_lowercase().as_str() {
        "checks" | "assertions" => "evidence.validation",
        "command" | "cmd" | "命令" => "evidence.command",
        "output" | "stdout" | "standard output" | "标准输出" => "evidence.stdout",
        "stderr" | "standard error" | "标准错误" => "evidence.stderr",
        "elapsed" => "evidence.elapsed",
        "source" => "evidence.source",
        "process" => "evidence.process",
        _ => return None,
    })
}

impl Item {
    pub(crate) fn section<'a>(&self, timeline: &'a Timeline) -> Option<&'a RunnerSection> {
        let part = self.part?;
        Some(&timeline.records[part.record].sections[part.section?])
    }

    fn text(self, detail: &CaseDetail, project: &std::path::Path) -> Option<String> {
        let timeline = &detail.timeline;
        if let Some(section) = self.section(timeline) {
            return crate::run_inspector::section_text(
                section,
                project,
                timeline.run_id.as_deref(),
            )
            .map(|p| p.text);
        }
        if let Row::Custom(root) = self.row
            && timeline.records[root].kind == "cli"
        {
            let record = &timeline.records[root];
            return Some(command(record).unwrap_or(&record.title).to_owned());
        }
        Some(self.row.view(detail).title)
    }

    fn inspector(self, app: &App, detail: &CaseDetail) -> crate::run_inspector::Inspector {
        let mut view = self.row.view(detail);
        let mut target = None;
        if let Row::Custom(root) = self.row {
            let timeline = &detail.timeline;
            let operation = &timeline.records[root];
            view.title = command(operation).unwrap_or(&operation.title).to_owned();
            view.sections.clear();
            for i in timeline.members(root) {
                if let Some(part) = self.part
                    && part.record == i
                {
                    target = part.section.map(|index| view.sections.len() + index);
                }
                view.sections
                    .extend(Evidence::custom(&timeline.records[i]).sections);
            }
        }
        crate::run_inspector::Inspector::open(app, view, false, target)
    }
}

impl App {
    /// Flatten only visible headers. Body lines scroll with their owning section.
    pub(crate) fn timeline_items(&self, tab: RunDetailTab) -> Vec<Item> {
        let mut items = Vec::new();
        let multiple = self
            .timeline_rows(tab)
            .filter(|(_, r)| matches!(r, Row::Custom(_)))
            .nth(1)
            .is_some();
        for (detail, row) in self.timeline_rows(tab) {
            if let Row::Custom(root) = *row {
                let timeline = &detail.timeline;
                timeline.card_items(root, !multiple || timeline.failed(root), &mut items);
            } else {
                items.push(Item {
                    row: row.clone(),
                    part: None,
                    expanded: false,
                });
            }
        }
        items
    }

    pub(crate) fn initial_detail_item(&self) -> usize {
        let Some(detail) = self
            .current_detail()
            .filter(|d| !d.timeline.records.is_empty())
        else {
            return 0;
        };
        let Some(tab @ (RunDetailTab::All | RunDetailTab::Custom(_))) = self.active_detail_tab()
        else {
            return 0;
        };
        let items = self.timeline_items(tab);
        items
            .iter()
            .position(|item| matches!(item.row, Row::Custom(i) if detail.timeline.failed(i)))
            .or_else(|| {
                items
                    .iter()
                    .position(|item| matches!(item.row, Row::Custom(_)))
            })
            .unwrap_or(0)
    }

    pub(crate) fn selected_timeline_item(&self) -> Option<Item> {
        let tab = self.active_detail_tab()?;
        if !matches!(tab, RunDetailTab::All | RunDetailTab::Custom(_)) {
            return None;
        }
        self.timeline_items(tab)
            .into_iter()
            .nth(self.explore_details_selection)
    }

    pub(crate) fn toggle_card(&mut self) -> bool {
        let Some(item) = self.selected_timeline_item() else {
            return false;
        };
        let Some(part) = item.part else { return false };
        let key = self.current_detail_key();
        let Some(detail) = self.explore_case_details.get_mut(&key) else {
            return false;
        };
        let timeline = &mut detail.timeline;
        if !item.expanded
            && let Some(section) = item.section(timeline)
            && (section.format != "assertions" || section.source.is_some())
        {
            let mut preview = crate::run_inspector::section_text(
                section,
                &self.project.root_dir,
                timeline.run_id.as_deref(),
            )
            .unwrap_or_else(|| Preview {
                text: t("evidence.unavailable").to_string(),
                json: false,
            });
            // Retain only a small preview. Full inspection and copy read the complete section.
            let limit = preview.text.char_indices().nth(8192).map(|(n, _)| n);
            if let Some(limit) = limit {
                preview.text.truncate(limit);
                preview.text.push('…');
                preview.text.shrink_to_fit();
            }
            timeline.cards.previews.insert(part, preview);
        } else {
            timeline.cards.previews.remove(&part);
        }
        timeline.cards.folds.insert(part, !item.expanded);
        self.explore_details_reveal = true;
        true
    }

    pub(crate) fn inspect_timeline_item(&mut self) {
        if let Some(item) = self.selected_timeline_item()
            && let Some(detail) = self.current_detail()
        {
            self.run_inspector = Some(item.inspector(self, detail));
        }
    }

    pub(crate) fn copy_timeline_text(&self) -> Option<String> {
        self.selected_timeline_item()?
            .text(self.current_detail()?, &self.project.root_dir)
    }
}

#[test]
fn evidence_links_require_an_unambiguous_operation_in_the_same_case() {
    let mut timeline = Timeline::default();
    let record = |id: &str, case: &str, parent: Option<&str>| {
        RunnerEvidence::from_event(&serde_json::json!({
            "type":"evidence","case_id":case,"id":id,"parent_id":parent,"kind":"cli",
            "redacted":true,"title":"sample","sections":[{"title":"stdout","format":"text","data":"ok"}]
        })).unwrap()
    };
    timeline.push(record("check", "a", Some("op")));
    timeline.push(record("op", "b", None));
    assert!(timeline.visible(0, None));
    timeline.push(record("op", "a", None));
    assert!(!timeline.visible(0, None));
    assert_eq!(timeline.members(2).collect::<Vec<_>>(), [2, 0]);
    timeline.push(record("op", "a", None));
    assert!(timeline.visible(0, None));
    assert_eq!(timeline.members(2).count(), 1);
}
