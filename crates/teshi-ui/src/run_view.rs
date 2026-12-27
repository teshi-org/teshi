//! GPUI run inspection with project-scoped step screenshots and replay history.

use std::sync::Arc;
use std::time::Duration;

use gpui::StatefulInteractiveElement;
use gpui::{
    App, Context, FocusHandle, Focusable, Image, ImageFormat, InteractiveElement, IntoElement,
    MouseButton, ObjectFit, ParentElement, Render, SharedString, Styled, StyledImage, Window, div,
    img, prelude::FluentBuilder, px, rgb,
};
use serde_json::Value;
use teshi_core::evidence::{Evidence, RunMetric, visible_on_step};

use crate::backend::{ApiRunEventDto, ApiScenarioSnapshot, SharedApiRunBackend};

fn capture_key(event: &Value) -> String {
    serde_json::json!([
        event["case_id"],
        event["step_id"],
        event["attempt"].as_u64().unwrap_or(1)
    ])
    .to_string()
}

/// A run capture requested by an external link, applied once its run loads.
#[derive(Debug, Clone)]
struct CaptureLink {
    run_id: String,
    file: Option<String>,
}

/// Lists project scenarios, starts a run, and shows step/exchange trees.
pub struct ApiRunView {
    backend: SharedApiRunBackend,
    focus_handle: FocusHandle,
    scenarios: Vec<ApiScenarioSnapshot>,
    selected: usize,
    events: Vec<ApiRunEventDto>,
    evidence_filter: Option<String>,
    status: SharedString,
    expand_plaintext: bool,
    expanded_exchange: Option<SharedString>,
    inspected_event: Option<usize>,
    reveal_generation: u64,
    started_here: bool,
    history: Vec<Value>,
    active_run: Option<String>,
    selected_step: Option<String>,
    selected_capture_key: Option<String>,
    screenshot: Option<Arc<Image>>,
    screenshot_detail: String,
    enlarged: bool,
    revision: u64,
    evidence_summary: String,
    pending_link: Option<CaptureLink>,
}

impl ApiRunView {
    /// Create an empty Run surface and load the scenario list.
    pub fn new(backend: SharedApiRunBackend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut view = Self {
            backend,
            focus_handle,
            scenarios: Vec::new(),
            selected: 0,
            events: Vec::new(),
            evidence_filter: None,
            status: "Select a scenario and press Run.".into(),
            expand_plaintext: false,
            expanded_exchange: None,
            inspected_event: None,
            reveal_generation: 0,
            started_here: false,
            history: Vec::new(),
            active_run: None,
            selected_step: None,
            selected_capture_key: None,
            screenshot: None,
            screenshot_detail: "Select a step to view its screenshot.".into(),
            enlarged: false,
            revision: 0,
            evidence_summary: String::new(),
            pending_link: None,
        };
        view.reload_scenarios(cx);
        view
    }

    /// Reload the scenario list from the host backend.
    pub fn reload_scenarios_public(&mut self, cx: &mut Context<Self>) {
        self.reload_scenarios(cx);
    }

    /// Start the currently selected scenario.
    pub fn run_selected_public(&mut self, cx: &mut Context<Self>) {
        self.run_selected(cx);
    }

    /// Open a history entry through the same path as its rendered control.
    pub fn open_history_public(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(id) = self
            .history
            .get(index)
            .and_then(|run| run["id"].as_str())
            .map(str::to_owned)
        {
            self.open_run(id, cx);
        }
    }

    /// Open a known replay identity, for example from an external host link.
    pub fn open_replay_public(&mut self, id: String, cx: &mut Context<Self>) {
        self.open_run(id, cx);
    }

    /// Open `run_id` and select its capture named `file`, from an external link.
    ///
    /// The link is applied after the scenario list and history reload, so it
    /// does not race the initial load. It stays pending until the run's events
    /// arrive; a capture still being recorded is selected once it appears. A
    /// run or file that does not exist reports that in the screenshot detail.
    /// Opening another run first discards the link.
    pub fn open_capture_public(
        &mut self,
        run_id: String,
        file: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.pending_link = Some(CaptureLink { run_id, file });
        self.reload_scenarios(cx);
    }

    /// Number of screenshot outcomes available for step selection.
    pub fn capture_count(&self) -> usize {
        self.events
            .iter()
            .filter(|event| event.type_name == "step_screenshot")
            .count()
    }

    /// Select a screenshot event through the same path as its rendered row.
    pub fn select_capture_public(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(event) = self
            .events
            .iter()
            .filter(|event| event.type_name == "step_screenshot")
            .nth(index)
            .map(|event| event.payload.clone())
        {
            self.select_screenshot(event, cx);
        }
    }

    /// Toggle image enlargement without changing the selected run or step.
    pub fn toggle_image_public(&mut self, cx: &mut Context<Self>) {
        if self.screenshot.is_some() {
            self.enlarged = !self.enlarged;
            cx.notify();
        }
    }

    /// Observable screenshot state mirrored by the local E2E dock.
    pub fn screenshot_state(&self) -> Value {
        let selected = self.events.iter().find(|event| {
            event.type_name == "step_screenshot"
                && self.selected_capture_key.as_deref()
                    == Some(capture_key(&event.payload).as_str())
        });
        serde_json::json!({"run_id":self.active_run,"step_id":self.selected_step,
            "image_ready":self.screenshot.is_some(),"enlarged":self.enlarged,
            "detail":self.screenshot_detail,"evidence_summary":self.evidence_summary,"history_count":self.history.len(),
            "step_status":selected.map(|event| &event.payload["status"]),
            "image_file":selected.map(|event| &event.payload["screenshot_file"])})
    }

    /// Toggle expansion of the latest HTTP exchange.
    pub fn toggle_expand_public(&mut self, cx: &mut Context<Self>) {
        self.toggle_expand(cx);
    }

    /// Status line shown on the Run surface.
    pub fn status_text(&self) -> String {
        self.status.to_string()
    }

    /// One-line summary of listed scenarios for the e2e DOM bridge.
    pub fn scenario_list_text(&self) -> String {
        if self.scenarios.is_empty() {
            return String::new();
        }
        self.scenarios
            .iter()
            .map(|scenario| format!("[{}] {}", scenario.engine_mode, scenario.name))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// One-line summary of inspect events for the e2e DOM bridge.
    pub fn events_text(&self) -> String {
        self.events
            .iter()
            .map(Self::render_event_summary)
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// Whether the inspect surface is showing expanded exchange details.
    pub fn secrets_expanded(&self) -> bool {
        self.expand_plaintext
    }

    fn reload_scenarios(&mut self, cx: &mut Context<Self>) {
        self.reset_inspection();
        self.started_here = false;
        self.revision += 1;
        let revision = self.revision;
        self.active_run = None;
        self.events.clear();
        self.evidence_filter = None;
        self.history.clear();
        self.selected_step = None;
        self.selected_capture_key = None;
        self.evidence_summary.clear();
        self.screenshot = None;
        self.enlarged = false;
        self.screenshot_detail = "Select a step to view its screenshot.".into();
        let backend = self.backend.clone();
        self.status = "Loading scenarios…".into();
        cx.spawn(async move |this, cx| {
            let result = backend.list_scenarios().await;
            let history = backend.replay_history().await;
            let _ = this.update(cx, |view, cx| {
                if view.revision != revision {
                    return;
                }
                match history {
                    Ok(history) => view.history = history,
                    Err(error) => {
                        view.screenshot_detail = format!("Cannot load replay history: {error}")
                    }
                }
                match result {
                    Ok(list) => {
                        view.scenarios = list;
                        if view.selected >= view.scenarios.len() {
                            view.selected = view.scenarios.len().saturating_sub(1);
                        }
                        view.status = format!("{} scenarios", view.scenarios.len()).into();
                    }
                    Err(error) => {
                        view.status = format!("Failed to list scenarios: {error}").into();
                    }
                }
                if let Some(link) = view.pending_link.as_ref() {
                    let run_id = link.run_id.clone();
                    view.open_run(run_id, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Selects the linked capture once its run's events are loaded.
    ///
    /// A running replay may not have published the capture yet, so the link
    /// stays pending until the run settles.
    fn apply_pending_link(&mut self, running: bool, cx: &mut Context<Self>) {
        let Some(link) = self.pending_link.as_ref() else {
            return;
        };
        if self.active_run.as_deref() != Some(link.run_id.as_str()) {
            return;
        }
        let Some(file) = link.file.clone() else {
            self.pending_link = None;
            return;
        };
        let event = self
            .events
            .iter()
            .find(|event| {
                event.type_name == "step_screenshot"
                    && event.payload["screenshot_file"].as_str() == Some(file.as_str())
            })
            .map(|event| event.payload.clone());
        match event {
            Some(event) => {
                self.pending_link = None;
                self.select_screenshot(event, cx);
            }
            None if !running => {
                self.pending_link = None;
                self.screenshot_detail = format!("Screenshot {file} is not part of this run.");
            }
            None => {}
        }
    }

    fn run_selected(&mut self, cx: &mut Context<Self>) {
        self.reset_inspection();
        self.started_here = false;
        let Some(scenario) = self.scenarios.get(self.selected) else {
            self.status = "No scenario selected".into();
            cx.notify();
            return;
        };
        let id = scenario.id.clone();
        if self.backend.supports_replay_history() {
            self.revision += 1;
            let revision = self.revision;
            self.events.clear();
            self.evidence_filter = None;
            self.active_run = None;
            self.selected_step = None;
            self.selected_capture_key = None;
            self.evidence_summary.clear();
            self.screenshot = None;
            self.enlarged = false;
            self.screenshot_detail = "Waiting for step screenshots…".into();
            self.status = format!("Starting {}…", scenario.name).into();
            let backend = self.backend.clone();
            cx.spawn(async move |this, cx| {
                let result = backend.begin_replay(&[id]).await;
                let _ = this.update(cx, |view, cx| {
                    if view.revision != revision {
                        return;
                    }
                    match result {
                        Ok(id) => {
                            view.open_run(id, cx);
                            view.started_here = true;
                        }
                        Err(error) => view.status = format!("Cannot start run: {error}").into(),
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let backend = self.backend.clone();
        self.revision += 1;
        let revision = self.revision;
        self.status = format!("Running {}…", scenario.name).into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = backend.start_run(&[id]).await;
            let _ = this.update(cx, |view, cx| {
                if view.revision != revision {
                    return;
                }
                match result {
                    Ok(events) => {
                        view.reset_inspection();
                        view.started_here = true;
                        view.events = events;
                        view.evidence_filter = None;
                        view.status = format!("Run finished ({} events)", view.events.len()).into();
                    }
                    Err(error) => view.status = format!("Run failed: {error}").into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_run(&mut self, id: String, cx: &mut Context<Self>) {
        if self
            .pending_link
            .as_ref()
            .is_some_and(|link| link.run_id != id)
        {
            self.pending_link = None;
        }
        self.reset_inspection();
        self.started_here = false;
        self.revision += 1;
        let revision = self.revision;
        self.active_run = Some(id.clone());
        self.events.clear();
        self.evidence_filter = None;
        self.selected_step = None;
        self.selected_capture_key = None;
        self.evidence_summary.clear();
        self.screenshot = None;
        self.enlarged = false;
        self.screenshot_detail = "Select a step to view its screenshot.".into();
        let backend = self.backend.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                let result = backend.replay_snapshot(&id).await;
                let history = backend.replay_history().await;
                let keep_polling = this
                    .update(cx, |view, cx| {
                        if view.revision != revision {
                            return false;
                        }
                        if let Ok(history) = history {
                            view.history = history;
                        }
                        match result {
                            Ok(snapshot) => {
                                view.events = snapshot["events"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .map(|payload| ApiRunEventDto {
                                        type_name: payload["type"]
                                            .as_str()
                                            .unwrap_or_default()
                                            .into(),
                                        payload: payload.clone(),
                                    })
                                    .collect();
                                let status = snapshot["status"].as_str().unwrap_or("unknown");
                                let test = snapshot["test_status"].as_str().filter(|s|!s.is_empty()).unwrap_or(status);
                                let raw_events: Vec<Value> = view.events.iter().map(|e|e.payload.clone()).collect();
                                let counts=teshi_core::replay_evidence::summarize(&raw_events,None);
                                let evidence=serde_json::to_value(&counts).unwrap_or(Value::Null);
                                let status=snapshot["acceptance_status"].as_str().filter(|s|!s.is_empty()).unwrap_or_else(||counts.acceptance(test));
                                view.status = format!("Tests: {test} · Evidence: {} · Acceptance: {status} · {id}",snapshot["evidence_status"].as_str().filter(|s|!s.is_empty()).unwrap_or_else(||counts.status())).into();
                                view.evidence_summary = format!("Required {} · Saved {} · Failed {} · Not executed {} · Missing {} · N/A {}",
                                    evidence["required"], evidence["saved"], evidence["failed"], evidence["not_executed"], evidence["missing"], evidence["not_applicable"]);
                                let events: Vec<Value> = view.events.iter().map(|e|e.payload.clone()).collect();
                                let features: std::collections::BTreeSet<&str> = events.iter().filter_map(|e|e["feature"].as_str()).collect();
                                for feature in features {
                                    let counts = teshi_core::replay_evidence::summarize(&events, Some(feature));
                                    view.evidence_summary.push_str(&format!("\n{feature}: required {}, saved {}, failed {}, not executed {}, missing {}",counts.required,counts.saved,counts.failed,counts.not_executed,counts.missing));
                                }
                                view.events.extend(teshi_core::replay_evidence::missing_capture_rows(&events).into_iter().map(|payload|ApiRunEventDto{type_name:"step_screenshot".into(),payload}));
                                view.apply_pending_link(snapshot["status"] == "running", cx);
                                cx.notify();
                                status == "running"
                            }
                            Err(error) => {
                                view.pending_link = None;
                                view.screenshot = None;
                                view.selected_step = None;
                                view.selected_capture_key = None;
                                view.evidence_summary.clear();
                                view.enlarged = false;
                                view.reset_inspection();
                                view.events.clear();
                                view.evidence_filter=None;
                                view.screenshot_detail =
                                    "This run is unavailable in the current project.".into();
                                view.status = format!("Cannot load run: {error}").into();
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
                executor.timer(Duration::from_millis(500)).await;
            }
        })
        .detach();
        cx.notify();
    }

    fn select_screenshot(&mut self, event: Value, cx: &mut Context<Self>) {
        let Some(run_id) = self.active_run.clone() else {
            return;
        };
        let Some(step_id) = event["step_id"].as_str().map(str::to_owned) else {
            return;
        };
        self.reset_inspection();
        let key = capture_key(&event);
        self.selected_capture_key = Some(key.clone());
        self.selected_step = Some(step_id.clone());
        self.screenshot = None;
        self.enlarged = false;
        self.screenshot_detail = match event["capture_status"].as_str() {
            Some("available") => "Loading screenshot…".into(),
            Some("not_applicable") => format!(
                "Screenshot not applicable: {}",
                event["message"].as_str().unwrap_or("nonvisual_step")
            ),
            Some("unsupported" | "not_executed") => format!(
                "Screenshot unavailable: {}",
                event["message"]
                    .as_str()
                    .unwrap_or("backend_capability_unavailable")
            ),
            Some("failed") => format!(
                "Screenshot capture failed: {}",
                event["message"].as_str().unwrap_or("Capture unavailable")
            ),
            _ => format!(
                "Screenshot missing: {}",
                event["message"]
                    .as_str()
                    .unwrap_or("capture_outcome_not_recorded")
            ),
        };
        let Some(filename) = event["screenshot_file"].as_str().map(str::to_owned) else {
            cx.notify();
            return;
        };
        let backend = self.backend.clone();
        let revision = self.revision;
        cx.spawn(async move |this, cx| {
            let result = backend.replay_image(&run_id, &filename).await;
            let _ = this.update(cx, |view, cx| {
                // Discard images arriving after a different step, run, or project was selected.
                if view.revision != revision || view.selected_capture_key.as_deref() != Some(&key) {
                    return;
                }
                match result {
                    Ok(bytes) => {
                        let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                            ImageFormat::Png
                        } else {
                            ImageFormat::Jpeg
                        };
                        view.screenshot = Some(Arc::new(Image::from_bytes(format, bytes)));
                        let scenario = event["scenario"]
                            .as_str()
                            .or_else(|| {
                                view.events
                                    .iter()
                                    .find(|candidate| {
                                        candidate.type_name == "start_case"
                                            && candidate.payload["case_id"] == event["case_id"]
                                    })
                                    .and_then(|candidate| candidate.payload["name"].as_str())
                            })
                            .unwrap_or("");
                        view.screenshot_detail = format!(
                            "{} · {}\n{} {} · {}\n{} · {} · {}",
                            event["feature"].as_str().unwrap_or(""),
                            scenario,
                            event["step_keyword"].as_str().unwrap_or(""),
                            event["step_text"].as_str().unwrap_or(""),
                            event["status"].as_str().unwrap_or(""),
                            event["captured_at"].as_str().unwrap_or(""),
                            event["source"].as_str().unwrap_or("unreported source"),
                            event["capture_timing"]
                                .as_str()
                                .unwrap_or("unreported timing")
                        );
                        if event["capture_status"] != "available" {
                            view.screenshot_detail.push_str(&format!(
                                "\nCapture incomplete: {}",
                                event["message"].as_str().unwrap_or("capture_failed")
                            ));
                        }
                    }
                    Err(error) => {
                        view.screenshot_detail = format!("Saved image cannot be loaded: {error}")
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reset_inspection(&mut self) {
        self.reveal_generation += 1;
        self.expand_plaintext = false;
        self.expanded_exchange = None;
        self.inspected_event = None;
    }

    fn inspect_event(&mut self, index: usize, cx: &mut Context<Self>) {
        let close = self.inspected_event == Some(index) && !self.expand_plaintext;
        self.reset_inspection();
        if !close && let Some(event) = self.events.get(index) {
            self.inspected_event = Some(index);
            let text = if event.type_name == "evidence" {
                teshi_core::evidence::RunnerEvidence::from_event(&event.payload)
                    .map(|item| Self::section_details(Evidence::custom(&item)))
                    .unwrap_or_else(|| "Evidence unavailable".into())
            } else {
                Self::exchange_details(&event.payload)
            };
            self.expanded_exchange = Some(text.into());
        }
        cx.notify();
    }

    fn exchange_details(payload: &Value) -> String {
        let Ok(exchange) = teshi_core::HttpExchange::from_value(payload) else {
            return "Exchange unavailable".into();
        };
        Self::section_details(Evidence::http(&exchange))
    }

    fn section_details(evidence: Evidence<'_>) -> String {
        let mut text = evidence.title;
        for section in evidence.sections {
            text.push_str(&format!("\n\n{}\n{}", section.title, section.text()));
        }
        text
    }

    fn toggle_expand(&mut self, cx: &mut Context<Self>) {
        if self.expand_plaintext {
            self.reset_inspection();
            self.status = "Showing redacted exchanges".into();
            cx.notify();
            return;
        }
        let Some(index) = self
            .inspected_event
            .filter(|i| {
                self.events
                    .get(*i)
                    .is_some_and(|e| e.type_name == "http_exchange")
            })
            .or_else(|| {
                self.events.iter().rposition(|e| {
                    e.type_name == "http_exchange"
                        && visible_on_step(
                            e.payload["step_id"].as_str(),
                            self.selected_step.as_deref(),
                        )
                })
            })
        else {
            self.status = "No HTTP exchange to expand".into();
            cx.notify();
            return;
        };
        if !self.started_here {
            self.inspect_event(index, cx);
            return;
        }
        let Some(id) = self
            .events
            .get(index)
            .and_then(|e| e.payload["exchange_id"].as_str())
            .map(str::to_owned)
        else {
            return;
        };
        self.reset_inspection();
        self.inspected_event = Some(index);
        self.expand_plaintext = true;
        let generation = self.reveal_generation;
        let backend = self.backend.clone();
        let executor = cx.background_executor().clone();
        self.status = "Loading exchange details…".into();
        cx.spawn(async move |this, cx| {
            let result = backend.get_exchange(&id, false).await;
            let shown = this
                .update(cx, |view, cx| {
                    if view.reveal_generation != generation {
                        return false;
                    }
                    let Some(response) = result.ok() else {
                        view.reset_inspection();
                        view.status = "Exchange unavailable".into();
                        cx.notify();
                        return false;
                    };
                    let value = response.get("exchange").unwrap_or(&response);
                    let Some(original) = view.events.get(index).map(|e| &e.payload) else {
                        view.reset_inspection();
                        cx.notify();
                        return false;
                    };
                    if value["exchange_id"] != id
                        || original["exchange_id"] != id
                        || value["case_id"] != original["case_id"]
                        || value["step_id"] != original["step_id"]
                        || !value["redacted"].is_boolean()
                    {
                        view.reset_inspection();
                        view.status = "Exchange unavailable".into();
                        cx.notify();
                        return false;
                    }
                    view.expanded_exchange = Some(Self::exchange_details(value).into());
                    view.status = if value["redacted"] == true {
                        "Showing redacted details".into()
                    } else {
                        "Showing plaintext for 30 seconds".into()
                    };
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if shown {
                executor.timer(Duration::from_secs(30)).await;
                let _ = this.update(cx, |view, cx| {
                    if view.reveal_generation == generation {
                        view.reset_inspection();
                        view.status = "Exchange details closed".into();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn custom_kind(event: &ApiRunEventDto) -> Option<&str> {
        if event.type_name != "evidence" || event.payload["redacted"] != true {
            return None;
        }
        event.payload["kind"].as_str()
    }

    fn render_event_summary(event: &ApiRunEventDto) -> String {
        match event.type_name.as_str() {
            "start_case" => format!(
                "case start {}",
                event
                    .payload
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            ),
            "start_step" => format!(
                "  step {}",
                event
                    .payload
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            ),
            "end_step" => format!(
                "  step {}",
                event
                    .payload
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("end")
            ),
            "step_screenshot" => format!(
                "  {} {} · {} · screenshot {}",
                event.payload["step_keyword"].as_str().unwrap_or(""),
                event.payload["step_text"].as_str().unwrap_or(""),
                event.payload["status"].as_str().unwrap_or(""),
                event.payload["capture_status"]
                    .as_str()
                    .unwrap_or("unavailable")
            ),
            "evidence" => teshi_core::evidence::RunnerEvidence::from_event(&event.payload)
                .map(|item| {
                    let view = Evidence::custom(&item);
                    format!("{}{}", if view.failed { "✗ " } else { "" }, view.title)
                })
                .unwrap_or_else(|| "Evidence unavailable".into()),
            "http_exchange" => {
                let method = event
                    .payload
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                let url = event
                    .payload
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let redacted = event
                    .payload
                    .get("redacted")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let mut summary = format!("    {method} {url}  redacted={redacted}");
                if let Some(status) = event.payload["status"].as_u64() {
                    summary.push_str(&format!(" · {status}"));
                }
                if let Some(ms) = event.payload["duration_ms"].as_u64() {
                    summary.push_str(&format!(" · {ms} ms"));
                }
                summary
            }
            "metric" => RunMetric::from_event(&event.payload).map_or_else(
                || "metric".into(),
                |metric| {
                    let view = Evidence::metric(&metric);
                    format!("{}{}", if view.failed { "✗ " } else { "" }, view.title)
                },
            ),
            "artifact" => {
                let view = Evidence::attachment(
                    event.payload["step_id"].as_str(),
                    event.payload["kind"].as_str().unwrap_or("File"),
                    event.payload["path"].as_str().unwrap_or_default(),
                );
                format!("{} · {}", view.title, view.sections[0].text())
            }
            "log" => event.payload["message"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            "case_passed" => format!(
                "case tests passed · evidence {} · acceptance {}",
                event.payload["evidence_status"]
                    .as_str()
                    .unwrap_or("unknown"),
                event.payload["acceptance_status"]
                    .as_str()
                    .unwrap_or("unknown")
            ),
            "case_failed" => format!(
                "case failed {}",
                event
                    .payload
                    .get("error")
                    .and_then(|v| v.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
            ),
            other => other.to_string(),
        }
    }
}

impl Focusable for ApiRunView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ApiRunView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.enlarged {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .p(px(16.))
                .gap(px(8.))
                .bg(rgb(0x11111b))
                .text_color(rgb(0xcdd6f4))
                .child(
                    div()
                        .id("replay-image-close")
                        .cursor_pointer()
                        .child("Close enlarged preview")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_image_public(cx);
                            }),
                        ),
                )
                .child(div().text_sm().child(self.screenshot_detail.clone()))
                .child(div().flex_1().min_h(px(0.)).w_full().when_some(
                    self.screenshot.clone(),
                    |element, image| {
                        element.child(img(image).size_full().object_fit(ObjectFit::Contain))
                    },
                ))
                .into_any_element();
        }
        let selected = self.selected;
        let mut seen = std::collections::HashSet::new();
        let kinds = self
            .events
            .iter()
            .filter_map(Self::custom_kind)
            .filter(|kind| seen.insert(*kind))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        div()
            .size_full()
            .flex()
            .flex_row()
            .gap(px(12.))
            .p(px(16.))
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            .track_focus(&self.focus_handle)
            .child(
                div()
                    .w(px(320.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("run-reload")
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x313244))
                                    .cursor_pointer()
                                    .child("Refresh")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.reload_scenarios(cx);
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("run-start")
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x313244))
                                    .cursor_pointer()
                                    .child("Run")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.run_selected(cx);
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("run-expand")
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .bg(rgb(0x313244))
                                    .cursor_pointer()
                                    .child(if self.expand_plaintext {
                                        "Hide details"
                                    } else if !self.started_here {
                                        "Inspect HTTP"
                                    } else {
                                        "Expand secrets"
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_expand(cx);
                                        }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .children(self.scenarios.iter().enumerate().map(
                                |(index, scenario)| {
                                    let selected = index == selected;
                                    div()
                                        .id(("api-scenario", index))
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(4.))
                                        .bg(if selected {
                                            rgb(0x45475a)
                                        } else {
                                            rgb(0x313244)
                                        })
                                        .child(format!(
                                            "[{}] {}",
                                            scenario.engine_mode, scenario.name
                                        ))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.reset_inspection();
                                                this.selected = index;
                                                cx.notify();
                                            }),
                                        )
                                },
                            )),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xa6adc8))
                            .child(self.status.clone())
                            .child(div().text_sm().child(self.evidence_summary.clone())),
                    )
                    .child(div().text_sm().child("Run history"))
                    .child(
                        div()
                            .id("replay-history")
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .children(self.history.iter().enumerate().map(|(index, run)| {
                                let id = run["id"].as_str().unwrap_or_default().to_string();
                                div()
                                    .id(("replay-run", index))
                                    .p(px(6.))
                                    .cursor_pointer()
                                    .bg(if self.active_run.as_deref() == Some(&id) {
                                        rgb(0x45475a)
                                    } else {
                                        rgb(0x313244)
                                    })
                                    .child(format!(
                                        "{} · {}",
                                        run["started_at"].as_str().unwrap_or(""),
                                        run["status"].as_str().unwrap_or("")
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.open_run(id.clone(), cx)
                                        }),
                                    )
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .overflow_hidden()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xa6adc8))
                            .child("Events (read-only inspect — no Gherkin editor)"),
                    )
                    .when(!kinds.is_empty(), |events| {
                        let choices = std::iter::once(None).chain(kinds.into_iter().map(Some));
                        events.child(
                            div()
                                .id("run-evidence-filters")
                                .flex()
                                .gap(px(6.))
                                .overflow_x_scroll()
                                .children(choices.enumerate().map(|(index, kind)| {
                                    let active = self.evidence_filter == kind;
                                    div()
                                        .id(("run-evidence-filter", index))
                                        .flex_shrink_0()
                                        .text_sm()
                                        .rounded(px(4.))
                                        .px(px(8.))
                                        .py(px(4.))
                                        .cursor_pointer()
                                        .bg(rgb(if active { 0x585b70 } else { 0x313244 }))
                                        .child(kind.clone().unwrap_or_else(|| "All".into()))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.reset_inspection();
                                                this.evidence_filter = kind.clone();
                                                cx.notify();
                                            }),
                                        )
                                })),
                        )
                    })
                    .child(
                        div()
                            .id("replay-events")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .children(
                                self.events
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, event)| {
                                        self.evidence_filter.as_deref().is_none_or(|kind| {
                                            Self::custom_kind(event) == Some(kind)
                                        })
                                    })
                                    .map(|(index, event)| {
                                        div()
                                            .id(("replay-event", index))
                                            .text_sm()
                                            .p(px(4.))
                                            .child(Self::render_event_summary(event))
                                            .when(
                                                matches!(
                                                    event.type_name.as_str(),
                                                    "http_exchange" | "evidence"
                                                ),
                                                |element| {
                                                    element
                                                        .cursor_pointer()
                                                        .bg(
                                                            if self.inspected_event == Some(index) {
                                                                rgb(0x45475a)
                                                            } else {
                                                                rgb(0x313244)
                                                            },
                                                        )
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.inspect_event(index, cx)
                                                            }),
                                                        )
                                                },
                                            )
                                            .when(event.type_name == "step_screenshot", |element| {
                                                let payload = event.payload.clone();
                                                element
                                                    .cursor_pointer()
                                                    .bg(
                                                        if self.selected_capture_key.as_deref()
                                                            == Some(
                                                                capture_key(&event.payload)
                                                                    .as_str(),
                                                            )
                                                        {
                                                            rgb(0x45475a)
                                                        } else {
                                                            rgb(0x313244)
                                                        },
                                                    )
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.select_screenshot(
                                                                payload.clone(),
                                                                cx,
                                                            )
                                                        }),
                                                    )
                                            })
                                    }),
                            ),
                    )
                    .when_some(self.expanded_exchange.clone(), |this, value| {
                        this.child(
                            div()
                                .text_sm()
                                .id("inspected-sections")
                                .max_h(px(320.))
                                .overflow_y_scroll()
                                .child(value),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(if self.enlarged { 760. } else { 360. }))
                    .min_w(px(200.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_sm().child("Step screenshot"))
                    .child(div().text_sm().child(self.screenshot_detail.clone()))
                    .when_some(self.screenshot.clone(), |panel, image| {
                        panel
                            .child(
                                div()
                                    .id("replay-image-toggle")
                                    .cursor_pointer()
                                    .child(if self.enlarged {
                                        "Close enlarged preview"
                                    } else {
                                        "Enlarge image"
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_image_public(cx);
                                        }),
                                    ),
                            )
                            .child(
                                img(image)
                                    .w_full()
                                    .h(px(if self.enlarged { 650. } else { 280. }))
                                    .object_fit(ObjectFit::Contain),
                            )
                    }),
            )
            .into_any_element()
    }
}

/// Redacted inspector smoke: never prints live secret material from a fixture.
#[cfg(test)]
mod tests {
    use super::{ApiRunView, Evidence};
    use crate::backend::ApiRunEventDto;
    use serde_json::json;

    #[test]
    fn screenshot_controls_preserve_selection_and_clear_project_state() {
        use crate::replay_fixture::{ReplayFixtureBackend, ReplayFixtureMode};
        use gpui::TestAppContext;
        use std::rc::Rc;
        let mut cx = TestAppContext::single();
        cx.skip_drawing();
        let backend = ReplayFixtureBackend::default();
        backend.reset(ReplayFixtureMode::Failed);
        let hosted = backend.clone();
        let window = cx.add_window(move |window, cx| ApiRunView::new(Rc::new(hosted), window, cx));
        let view = window.root(&mut cx).unwrap();
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.run_selected_public(cx));
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.select_capture_public(1, cx));
        cx.run_until_parked();
        let selected = cx.read(|cx| view.read(cx).screenshot_state());
        assert_eq!(selected["image_ready"], true);
        assert_eq!(selected["step_status"], "failed");
        view.update(&mut cx, |view, cx| view.toggle_image_public(cx));
        assert_eq!(
            cx.read(|cx| view.read(cx).screenshot_state())["enlarged"],
            true
        );
        view.update(&mut cx, |view, cx| view.toggle_image_public(cx));
        assert_eq!(cx.read(|cx| view.read(cx).screenshot_state()), selected);
        backend.switch_project();
        view.update(&mut cx, |view, cx| view.reload_scenarios_public(cx));
        cx.run_until_parked();
        let cleared = cx.read(|cx| view.read(cx).screenshot_state());
        assert_eq!(cleared["image_ready"], false);
        assert!(cleared["run_id"].is_null());
        assert!(cleared["step_id"].is_null());
        assert_eq!(cleared["history_count"], 0);
        cx.quit();
    }

    #[test]
    fn missing_image_and_capture_failure_do_not_display_previous_step_image() {
        use crate::replay_fixture::{ReplayFixtureBackend, ReplayFixtureMode};
        use gpui::TestAppContext;
        use std::rc::Rc;
        for mode in [
            ReplayFixtureMode::Missing,
            ReplayFixtureMode::CaptureFailed,
            ReplayFixtureMode::Unsupported,
        ] {
            let mut cx = TestAppContext::single();
            cx.skip_drawing();
            let backend = ReplayFixtureBackend::default();
            backend.reset(mode);
            let window =
                cx.add_window(move |window, cx| ApiRunView::new(Rc::new(backend), window, cx));
            let view = window.root(&mut cx).unwrap();
            cx.run_until_parked();
            view.update(&mut cx, |view, cx| view.run_selected_public(cx));
            cx.run_until_parked();
            if mode == ReplayFixtureMode::Missing {
                view.update(&mut cx, |view, cx| view.select_capture_public(1, cx));
                cx.run_until_parked();
                assert_eq!(
                    cx.read(|cx| view.read(cx).screenshot_state())["image_ready"],
                    true
                );
            }
            view.update(&mut cx, |view, cx| view.select_capture_public(0, cx));
            cx.run_until_parked();
            let state = cx.read(|cx| view.read(cx).screenshot_state());
            assert_eq!(state["image_ready"], false);
            assert_eq!(state["step_status"], "passed");
            let detail = state["detail"].as_str().unwrap();
            assert!(
                detail.contains(match mode {
                    ReplayFixtureMode::Missing => "cannot be loaded",
                    ReplayFixtureMode::CaptureFailed => "capture failed",
                    _ => "Fixture capture unavailable",
                }),
                "{detail}"
            );
            if mode != ReplayFixtureMode::Missing {
                let status = cx.read(|cx| view.read(cx).status_text());
                assert!(status.contains("Acceptance: incomplete"), "{status}");
                assert!(detail.contains("Fixture capture unavailable"), "{detail}");
            }
            cx.quit();
        }
    }

    #[test]
    fn replay_history_restores_original_images_after_reopening() {
        use crate::replay_fixture::{ReplayFixtureBackend, ReplayFixtureMode};
        use gpui::TestAppContext;
        use std::rc::Rc;
        let mut cx = TestAppContext::single();
        cx.skip_drawing();
        let backend = ReplayFixtureBackend::default();
        backend.reset(ReplayFixtureMode::Success);
        let earlier = backend.seed_run();
        let later = backend.seed_run();
        let hosted = backend.clone();
        let window = cx.add_window(move |window, cx| ApiRunView::new(Rc::new(hosted), window, cx));
        let view = window.root(&mut cx).unwrap();
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.open_history_public(1, cx));
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.select_capture_public(0, cx));
        cx.run_until_parked();
        let original = cx.read(|cx| view.read(cx).screenshot_state());
        assert_eq!(original["run_id"], earlier);
        assert!(original["image_file"].as_str().unwrap().contains(&earlier));
        view.update(&mut cx, |view, cx| view.open_history_public(0, cx));
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.select_capture_public(0, cx));
        cx.run_until_parked();
        let current = cx.read(|cx| view.read(cx).screenshot_state());
        assert_eq!(current["run_id"], later);
        assert_ne!(current["image_file"], original["image_file"]);
        backend.set_closed(true);
        view.update(&mut cx, |view, cx| view.reload_scenarios_public(cx));
        cx.run_until_parked();
        backend.set_closed(false);
        view.update(&mut cx, |view, cx| view.reload_scenarios_public(cx));
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.open_history_public(1, cx));
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.select_capture_public(0, cx));
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| view.read(cx).screenshot_state()), original);
        cx.quit();
    }

    #[test]
    fn active_replay_shows_earlier_image_and_discards_late_project_response() {
        use crate::replay_fixture::{ReplayFixtureBackend, ReplayFixtureMode};
        use gpui::TestAppContext;
        use std::rc::Rc;
        let mut cx = TestAppContext::single();
        cx.skip_drawing();
        let backend = ReplayFixtureBackend::default();
        backend.reset(ReplayFixtureMode::Running);
        let hosted = backend.clone();
        let window = cx.add_window(move |window, cx| ApiRunView::new(Rc::new(hosted), window, cx));
        let view = window.root(&mut cx).unwrap();
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.run_selected_public(cx));
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| view.select_capture_public(0, cx));
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| view.read(cx).screenshot_state())["image_ready"],
            true
        );
        assert!(
            cx.read(|cx| view.read(cx).status_text())
                .contains("running")
        );
        view.update(&mut cx, |view, cx| view.select_capture_public(0, cx));
        // The image request is pending on the foreground executor at this point.
        backend.switch_project();
        view.update(&mut cx, |view, cx| view.reload_scenarios_public(cx));
        cx.run_until_parked();
        let state = cx.read(|cx| view.read(cx).screenshot_state());
        assert_eq!(state["image_ready"], false);
        assert!(state["run_id"].is_null());
        assert!(state["step_id"].is_null());
        cx.quit();
    }

    #[test]
    fn test_capture_link_opens_the_linked_run_and_screenshot() {
        use crate::replay_fixture::{ReplayFixtureBackend, ReplayFixtureMode};
        use gpui::TestAppContext;
        use std::rc::Rc;
        let mut cx = TestAppContext::single();
        cx.skip_drawing();
        let backend = ReplayFixtureBackend::default();
        backend.reset(ReplayFixtureMode::Failed);
        let earlier = backend.seed_run();
        backend.seed_run();
        let hosted = backend.clone();
        let window = cx.add_window(move |window, cx| ApiRunView::new(Rc::new(hosted), window, cx));
        let view = window.root(&mut cx).unwrap();
        // Linking before the constructor's load settles must not drop either.
        let file = format!("{earlier}-step2.png");
        view.update(&mut cx, |view, cx| {
            view.open_capture_public(earlier.clone(), Some(file.clone()), cx)
        });
        cx.run_until_parked();
        let state = cx.read(|cx| view.read(cx).screenshot_state());
        assert_eq!(state["run_id"], earlier.as_str(), "{state}");
        assert_eq!(state["image_file"], file.as_str(), "{state}");
        assert_eq!(state["image_ready"], true, "{state}");
        assert_eq!(state["step_status"], "failed", "{state}");
        assert_eq!(state["history_count"], 2, "{state}");
        assert!(
            !cx.read(|cx| view.read(cx).scenario_list_text()).is_empty(),
            "the scenario list still loads"
        );
        cx.quit();
    }

    #[test]
    fn test_capture_link_reports_a_screenshot_missing_from_its_run() {
        use crate::replay_fixture::{ReplayFixtureBackend, ReplayFixtureMode};
        use gpui::TestAppContext;
        use std::rc::Rc;
        let mut cx = TestAppContext::single();
        cx.skip_drawing();
        let backend = ReplayFixtureBackend::default();
        backend.reset(ReplayFixtureMode::Success);
        let run = backend.seed_run();
        let hosted = backend.clone();
        let window = cx.add_window(move |window, cx| ApiRunView::new(Rc::new(hosted), window, cx));
        let view = window.root(&mut cx).unwrap();
        cx.run_until_parked();
        view.update(&mut cx, |view, cx| {
            view.open_capture_public(run.clone(), Some("other.png".into()), cx)
        });
        cx.run_until_parked();
        let state = cx.read(|cx| view.read(cx).screenshot_state());
        assert_eq!(state["run_id"], run.as_str(), "{state}");
        assert_eq!(state["image_ready"], false, "{state}");
        let detail = state["detail"].as_str().unwrap();
        assert!(
            detail.contains("other.png is not part of this run"),
            "{detail}"
        );
        // The link is spent: a later reload does not reopen it.
        view.update(&mut cx, |view, cx| view.reload_scenarios_public(cx));
        cx.run_until_parked();
        assert!(cx.read(|cx| view.read(cx).screenshot_state())["run_id"].is_null());
        cx.quit();
    }

    #[test]
    fn exchange_inspection_shows_sections_from_the_selected_record() {
        let text = ApiRunView::exchange_details(&json!({"exchange_id":"e","redacted":true,
            "request_headers":{"Authorization":"***"},"status":401,
            "asserts":[{"name":"status","passed":false,"expected":200,"actual":401}]}));
        for expected in [
            "Request headers",
            "Authorization",
            "***",
            "Response body",
            "expected 200 · actual 401",
        ] {
            assert!(text.contains(expected), "{text}");
        }
    }

    #[test]
    fn custom_event_inspects_inline_sections_and_leaves_files_as_metadata() {
        let mut event = ApiRunEventDto {
            type_name: "evidence".into(),
            payload: serde_json::json!({
                "type":"evidence","redacted":true,"kind":"cli","id":"x","case_id":"c","title":"Check",
                "sections":[{"title":"Output","format":"text","data":"passed"},
                    {"title":"Report","format":"file","source":{"type":"file","path":"files/result.xml"}}]
            }),
        };
        assert_eq!(ApiRunView::custom_kind(&event), Some("cli"));
        assert_eq!(ApiRunView::render_event_summary(&event), "cli · Check");
        let item = teshi_core::evidence::RunnerEvidence::from_event(&event.payload).unwrap();
        let text = ApiRunView::section_details(Evidence::custom(&item));
        assert!(text.contains("Output\npassed"));
        assert!(text.contains("Report\nfiles/result.xml"));
        event.payload["redacted"] = serde_json::json!(false);
        assert_eq!(ApiRunView::custom_kind(&event), None);
        assert_eq!(
            ApiRunView::render_event_summary(&event),
            "Evidence unavailable"
        );
    }

    #[test]
    fn event_summary_keeps_redacted_flag() {
        let event = ApiRunEventDto {
            type_name: "http_exchange".into(),
            payload: json!({
                "method": "POST",
                "url": "https://example.test/users",
                "redacted": true,
                "request_headers": {"Authorization": "***"}
            }),
        };
        let summary = ApiRunView::render_event_summary(&event);
        assert!(summary.contains("redacted=true"));
        assert!(!summary.to_lowercase().contains("bearer"));
    }
}
