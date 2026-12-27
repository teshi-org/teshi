//! Preserve arrival order without duplicating HTTP bodies, logs or attachments.
use crate::app::{App, CaseDetail, RunDetailTab};
use teshi_core::evidence::{Evidence, RunnerEvidence, visible_on_step};

#[derive(Debug, Clone, Default)]
pub(crate) struct Timeline {
    pub run_id: Option<String>,
    pub records: Vec<RunnerEvidence>,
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
                    visible_on_step(r.step(d), step)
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
            if visible_on_step(item.step_id.as_deref(), step) && kinds.insert(&item.kind) {
                tabs.push(RunDetailTab::Custom(i));
            }
        }
        if !kinds.is_empty() {
            tabs.insert(0, RunDetailTab::All);
        } else if tabs.len() > 1 {
            tabs.push(RunDetailTab::All);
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
            .find(|item| visible_on_step(item.step_id.as_deref(), selected) && item.failed())?;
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
            return &item.kind;
        }
        tab.label()
    }
}
