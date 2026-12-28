//! Headless TUI performance benchmark harness using `ratatui::backend::TestBackend`.
//!
//! Compiled only when `--features bench` is enabled. Measures frame draw time
//! (p50/p95/p99/max), input-to-render latency, unnecessary redraw counts, and
//! exact heap allocations per frame via caller-supplied allocation counters.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseEvent, MouseEventKind,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::json;
use teshi_agent_daemon::{DaemonEvent, SequencedEvent};

use crate::app::{
    AiChatMessage, AiRole, AiStatus, App, CaseDetail, ColumnFocus, MainTab, RunDetailTab, RunStatus,
};
use crate::keymap::Action;

/// Allocation counters sampled around a measured region.
#[derive(Debug, Clone, Copy, Default)]
pub struct AllocSnapshot {
    /// Total number of heap allocations (`alloc` + `realloc`).
    pub allocs: u64,
    /// Total bytes requested across heap allocations.
    pub bytes: u64,
}

/// Summary statistics for one benchmark scenario.
#[derive(Debug, Clone)]
pub struct BenchResult {
    /// Short scenario identifier.
    pub name: String,
    /// Number of measured frames or operations.
    pub samples: usize,
    /// 50th percentile duration in microseconds.
    pub p50_us: f64,
    /// 95th percentile duration in microseconds.
    pub p95_us: f64,
    /// 99th percentile duration in microseconds.
    pub p99_us: f64,
    /// Maximum duration in microseconds.
    pub max_us: f64,
    /// Average heap allocations per measured frame/operation.
    pub allocs_per_op: f64,
    /// Average heap bytes allocated per measured frame/operation.
    pub bytes_per_op: f64,
    /// Optional extra diagnostic note (e.g. redraw count, queue latency).
    pub note: String,
}

fn summarize(
    name: impl Into<String>,
    mut samples_ns: Vec<u64>,
    total_allocs: u64,
    total_bytes: u64,
    note: impl Into<String>,
) -> BenchResult {
    samples_ns.sort_unstable();
    let n = samples_ns.len().max(1);
    let pct = |p: f64| -> f64 {
        let idx = (((n - 1) as f64) * p).round() as usize;
        samples_ns[idx.min(n - 1)] as f64 / 1_000.0
    };
    BenchResult {
        name: name.into(),
        samples: samples_ns.len(),
        p50_us: pct(0.50),
        p95_us: pct(0.95),
        p99_us: pct(0.99),
        max_us: *samples_ns.last().unwrap_or(&0) as f64 / 1_000.0,
        allocs_per_op: total_allocs as f64 / n as f64,
        bytes_per_op: total_bytes as f64 / n as f64,
        note: note.into(),
    }
}

fn new_terminal() -> Terminal<TestBackend> {
    Terminal::new(TestBackend::new(120, 40)).expect("test backend terminal")
}

fn build_large_feature_source(scenario_count: usize, steps_per_scenario: usize) -> String {
    let mut out = String::with_capacity(scenario_count * steps_per_scenario * 64);
    out.push_str("@regression @perf\nFeature: Large E-Commerce Checkout Pipeline\n");
    out.push_str("  Background:\n");
    out.push_str("    Given the test environment is initialized with clean seed data\n");
    out.push_str("    And the catalog service responds within 50ms\n\n");
    for s in 0..scenario_count {
        let _ = writeln!(out, "  @case_{s:04} @checkout");
        let _ = writeln!(
            out,
            "  Scenario: Checkout flow variant {s:04} with coupon and tax calculation"
        );
        for st in 0..steps_per_scenario {
            let kw = match st % 4 {
                0 => "Given",
                1 => "When",
                2 => "Then",
                _ => "And",
            };
            let _ = writeln!(
                out,
                "    {kw} user {s} verifies step {st} against ledger entry \"ORD-{s:04}-{st:03}\" with amount 199.95"
            );
        }
        out.push('\n');
    }
    out
}

fn build_large_markdown_doc(sections: usize) -> String {
    let mut out = String::with_capacity(sections * 512);
    out.push_str("# System Architecture & Performance Specification\n\n");
    for i in 0..sections {
        let _ = writeln!(out, "## Section {i:03}: Subsystem Pipeline and Caching\n");
        let _ = writeln!(
            out,
            "The **pipeline stage {i}** processes incoming *events* with `O(1)` amortized cost, ensuring deterministic latency under heavy load and preventing starvation across interactive views.\n"
        );
        let _ = writeln!(out, "- Validate payload checksum for batch `{i}`");
        let _ = writeln!(
            out,
            "- Coalesce consecutive viewport scrolls and pointer moves"
        );
        let _ = writeln!(
            out,
            "- Preserve terminal safety invariants and RAII cleanup on panic\n"
        );
        let _ = writeln!(out, "```rust");
        let _ = writeln!(out, "fn process_stage_{i}(input: &[u8]) -> usize {{");
        let _ = writeln!(out, "    input.iter().filter(|&&b| b != 0).count()");
        let _ = writeln!(out, "}}");
        let _ = writeln!(out, "```\n");
    }
    out
}

fn populate_large_chat(app: &mut App, pairs: usize) {
    app.active_tab = MainTab::Ai;
    app.ai_input_focused = false;
    let agent = app.agent_mut();
    agent.messages_mut().clear();
    let base_ts = 1_760_000_000_000i64;
    for i in 0..pairs {
        agent.messages_mut().push(AiChatMessage {
            role: AiRole::User,
            content: format!(
                "Analyze performance trace #{i:03} for the TUI renderer and explain why frame latency spiked during continuous scrolling."
            ),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: Some(base_ts + (i as i64) * 60_000),
        });
        let reply = format!(
            "### Trace #{i:03} Analysis\n\n\
            Observed frame draw spikes caused by **full-history projection** and repeated Markdown wrapping.\n\n\
            - Item A: Avoid scanning all `{i}` prior turns on every scroll tick.\n\
            - Item B: Virtualize visible rows and cache wrapped `Line` layouts per width.\n\
            - Item C: Coalesce high-frequency daemon stream deltas without starving keystrokes.\n\n\
            ```rust\n\
            pub fn render_visible_slice_{i}(rows: &[&str], offset: usize, height: usize) -> usize {{\n\
                rows.iter().skip(offset).take(height).map(|r| r.len()).sum()\n\
            }}\n\
            ```\n\n\
            | Metric | Before | Target |\n\
            | --- | --- | --- |\n\
            | Draw p99 | 12.4ms | <0.2ms |\n\
            | Allocs/frame | 8500 | <150 |\n"
        );
        let answer_idx = agent.messages().len();
        agent.messages_mut().push(AiChatMessage {
            role: AiRole::Assistant,
            content: reply,
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            source: None,
            activity: None,
            timestamp_ms: Some(base_ts + (i as i64) * 60_000 + 15_000),
        });
        agent.completed_answers.insert(answer_idx);
    }
    agent.chat.revision = agent.chat.revision.wrapping_add(1);
}

fn populate_large_run_details(app: &mut App, log_lines: usize, exchange_count: usize) {
    populate_capture(app, log_lines, exchange_count, false);
}

fn populate_capture(app: &mut App, log_lines: usize, exchange_count: usize, attachment: bool) {
    app.explore_case_map.insert("case-01".into(), (0, 0));
    let mut logs = Vec::with_capacity(log_lines);
    for i in 0..log_lines {
        logs.push(format!(
            "2026-12-25T14:00:{:02}.{:03}Z INFO  runner::step[case-01] Executed assertion #{i:05} status=ok elapsed_us={}",
            (i / 1000) % 60,
            i % 1000,
            120 + (i % 800)
        ));
    }
    let large_body = json!({
        "order_id": "ORD-2026-998877",
        "items": (0..40).map(|k| json!({
            "sku": format!("SKU-{k:04}"),
            "name": format!("Ergonomic Mechanical Switch Pack #{k}"),
            "qty": (k % 5) + 1,
            "price_cents": 2995 + k * 10,
            "metadata": { "warehouse": "us-west-2", "checksum": format!("{k:016x}") }
        })).collect::<Vec<_>>()
    });
    let mut exchanges = Vec::with_capacity(exchange_count);
    for i in 0..exchange_count {
        exchanges.push(teshi_core::HttpExchange {
            type_name: "http_exchange".into(),
            exchange_id: format!("ex-{i:04}"),
            case_id: Some("case-01".into()),
            step_id: Some("step-01".into()),
            template: format!("api/orders/verify_{i:03}.yaml"),
            method: if i % 2 == 0 { "POST" } else { "GET" }.into(),
            url: format!("https://api.example.test/v2/orders/{i:04}/verify"),
            request_headers: json!({
                "content-type": "application/json",
                "x-request-id": format!("req-{i:06}"),
                "accept": "application/json"
            }),
            request_body: large_body.clone(),
            status: Some(if i % 17 == 0 { 500 } else { 200 }),
            response_headers: json!({
                "content-type": "application/json; charset=utf-8",
                "x-trace-id": format!("trace-{i:06}")
            }),
            response_body: if attachment {
                json!({"attachment": "A".repeat(2*1024*1024)})
            } else {
                large_body.clone()
            },
            duration_ms: Some(12 + (i as u64 % 90)),
            extract: json!({"order_id": format!("ORD-{i:04}")}),
            asserts: Vec::new(),
            redacted: true,
        });
    }
    app.explore_case_details.insert(
        (0, 0),
        CaseDetail {
            case_id: "case-01".into(),
            status: RunStatus::Passed,
            duration_ms: Some(4321),
            message: Some("All scenario assertions passed cleanly.".into()),
            stack: None,
            attachments: Vec::new(),
            logs: logs
                .into_iter()
                .map(|message| crate::runner::RunLog {
                    message,
                    step_id: None,
                })
                .collect(),
            exchanges: exchanges.into_iter().map(Into::into).collect(),
            metrics: Vec::new(),
            steps: Vec::new(),
            started_at: Some("2026-12-25T14:00:00Z".into()),
            screenshots: Vec::new(),
            historical: false,
            timeline: Default::default(),
        },
    );
}

fn make_app_with_feature(feature_src: &str) -> (App, tempfile::TempDir, tempfile::TempDir) {
    let project = tempfile::tempdir().expect("temp project");
    let store = tempfile::tempdir().expect("temp req store");
    let feature_path = project.path().join("bench.feature");
    std::fs::write(&feature_path, feature_src).expect("write feature");
    let app = App::from_file(
        &feature_path,
        crate::config::load_config_for_project(project.path()).expect("load config"),
        store.path().to_path_buf(),
    )
    .expect("construct app");
    (app, project, store)
}

/// Separate event handling from draw, including Ratatui's diff and backend flush.
/// Preallocate all samples outside the allocation measurement window.
struct FrameProfile {
    queue: Vec<u64>,
    draw: Vec<u64>,
    backend: Vec<u64>,
    allocations: AllocSnapshot,
}

impl FrameProfile {
    fn new() -> Self {
        Self {
            queue: Vec::with_capacity(1000),
            draw: Vec::with_capacity(1000),
            backend: Vec::with_capacity(1000),
            allocations: AllocSnapshot::default(),
        }
    }

    fn paint(
        &mut self,
        terminal: &mut Terminal<TestBackend>,
        app: &mut App,
        ready: Instant,
        sample: fn() -> AllocSnapshot,
    ) {
        let before = sample();
        let start = Instant::now();
        let mut render = Duration::ZERO;
        terminal
            .draw(|frame| {
                let t = Instant::now();
                crate::ui::render(frame, app);
                render = t.elapsed();
            })
            .unwrap();
        let draw = start.elapsed();
        let after = sample();
        self.allocations.allocs += after.allocs - before.allocs;
        self.allocations.bytes += after.bytes - before.bytes;
        self.queue.push((start - ready).as_nanos() as u64);
        self.draw.push(draw.as_nanos() as u64);
        self.backend
            .push(draw.saturating_sub(render).as_nanos() as u64);
    }

    fn record(self, results: &mut Vec<BenchResult>) {
        let name = results
            .last()
            .unwrap()
            .name
            .split(':')
            .next()
            .unwrap()
            .to_owned();
        let queue = summarize(
            format!("{name} queue"),
            self.queue,
            0,
            0,
            "ready to draw start, allocations included in total",
        );
        let backend = summarize("backend", self.backend, 0, 0, "");
        results.push(queue);
        results.push(summarize(
            format!("{name} draw"),
            self.draw,
            self.allocations.allocs,
            self.allocations.bytes,
            format!("outside render callback p50={:.1}us", backend.p50_us),
        ));
    }
}

/// Runs the full headless TUI benchmark suite and returns structured metrics.
///
/// `sample_alloc` must return the monotonic cumulative allocation count and
/// bytes allocated so far from the benchmark binary's global allocator.
pub fn run_all_benchmarks(sample_alloc: fn() -> AllocSnapshot) -> Vec<BenchResult> {
    let mut results = Vec::new();

    // ------------------------------------------------------------------
    // A1: Rapid keyboard scrolling in AI Chat (~10,000+ rendered lines)
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: Chat Bench\n  Scenario: S\n    Given a\n");
        populate_large_chat(&mut app, 320); // ~10,000+ wrapped lines
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        // Warm up initial layout cache.
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();
        let max_scroll = app.chat_max_scroll.map(|(_, m)| m).unwrap_or(0);

        let mut samples = Vec::with_capacity(1000);
        let a0 = sample_alloc();
        for i in 0..1000 {
            let action = if (i / 250) % 2 == 0 {
                Action::AiScrollUp
            } else {
                Action::AiScrollDown
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A1: AI Chat rapid scroll (1k keys, ~10k lines)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("max_scroll={max_scroll} rows"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A2: Gherkin Editor rapid navigation at row ~8,500 of 10,000 lines
    // ------------------------------------------------------------------
    {
        let src = build_large_feature_source(400, 22); // ~10,000 lines
        let line_count = src.lines().count();
        let (mut app, _p, _s) = make_app_with_feature(&src);
        app.active_tab = MainTab::Explore;
        app.explore_edit_mode = true;
        app.explore_focus = ColumnFocus::Step;
        app.cursor_row = line_count.saturating_sub(1500);
        app.scroll_row = app.cursor_row.saturating_sub(10);
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(1000);
        let a0 = sample_alloc();
        for i in 0..1000 {
            let action = if i < 500 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A2: Gherkin Editor nav (1k keys @ row 8.5k/10k)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("lines={line_count}"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A3: Run Details Logs rapid scrolling (10,000 log lines)
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: Logs\n  Scenario: Big\n    Given a step\n");
        app.active_tab = MainTab::Explore;
        app.explore_focus = ColumnFocus::Details;
        app.explore_details_tab = RunDetailTab::Logs;
        app.explore_details_tab_pinned = true;
        populate_large_run_details(&mut app, 10_000, 0);
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(1000);
        let a0 = sample_alloc();
        for i in 0..1000 {
            let action = if i < 500 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A3: Run Details Logs scroll (1k keys, 10k logs)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            "10,000 log lines",
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A4: Requirements Markdown Preview rapid scrolling (~10,000 lines)
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) = make_app_with_feature("Feature: Req\n  Scenario: S\n    Given a\n");
        app.active_tab = MainTab::Requirements;
        app.authoring_ui.focus = crate::authoring_tab::RequirementsFocus::Editor;
        app.authoring_ui.editor_mode = crate::authoring_tab::RequirementsEditorMode::Preview;
        let doc = build_large_markdown_doc(850); // ~10,000+ rendered lines
        app.authoring_ui.buffer = crate::editor_buffer::EditorBuffer::from_string(doc);
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();
        let preview_lines = app.authoring_ui.preview().lines.len();

        let mut samples = Vec::with_capacity(1000);
        let a0 = sample_alloc();
        for i in 0..1000 {
            let action = if i < 500 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A4: Requirements Preview scroll (1k keys, 10k lines)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("preview_lines={preview_lines}"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A5: Explore Steps rapid navigation (1,000 steps in one scenario)
    // ------------------------------------------------------------------
    {
        let src = build_large_feature_source(1, 1000);
        let (mut app, _p, _s) = make_app_with_feature(&src);
        app.active_tab = MainTab::Explore;
        app.explore_focus = ColumnFocus::Step;
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(1000);
        let a0 = sample_alloc();
        for i in 0..1000 {
            let action = if i < 500 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A5: Explore Steps nav (1k keys, 1k steps)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            "1,000 scenario steps",
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // B1: Heavy concurrent daemon token streaming + active user scrolling
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: Stream\n  Scenario: S\n    Given a\n");
        populate_large_chat(&mut app, 200); // ~6,500 historical lines
        let sid = "bench-session-1".to_string();
        app.agent_mut().daemon_session_id = Some(sid.clone());
        app.agent_mut().status = AiStatus::Waiting;
        app.agent_mut().task_started = Some(Instant::now());
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let chunks = [
            "Analyzing the **streaming render pipeline** ",
            "and caching boundaries for `chat.rs`.\n",
            "- First: avoid re-hashing every message on each token.\n",
            "- Second: incremental partial response layout.\n",
            "```rust\nfn fast_delta(buf: &mut String, tok: &str) {\n",
            "    buf.push_str(tok);\n}\n```\n\n",
        ];

        // 400 streaming frames interleaved with user scroll events.
        let mut samples = Vec::with_capacity(400);
        let a0 = sample_alloc();
        for i in 0..400 {
            let t0 = Instant::now();
            app.apply_daemon_event(SequencedEvent {
                seq: i as u64 + 1,
                event: DaemonEvent::StreamDelta {
                    session_id: sid.clone(),
                    is_reasoning: false,
                    delta: chunks[i % chunks.len()].to_string(),
                },
            });
            if i % 4 == 0 {
                app.handle_action(if i % 8 == 0 {
                    Action::AiScrollUp
                } else {
                    Action::AiScrollDown
                })
                .unwrap();
            }
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        let partial_bytes = app.agent().partial_response().len();
        results.push(summarize(
            "B1: Concurrent daemon stream + scroll (400 deltas)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("200 hist msgs, partial={partial_bytes}B"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // B1-latency: Input-to-render queue latency under 500-event daemon burst
    // ------------------------------------------------------------------
    {
        struct SliceSource {
            events: VecDeque<Event>,
        }
        impl crate::TerminalEventSource for SliceSource {
            fn next_event(&mut self, _timeout: Duration) -> anyhow::Result<Option<Event>> {
                Ok(self.events.pop_front())
            }
        }

        let (mut app, _p, _s) =
            make_app_with_feature("Feature: Queue\n  Scenario: S\n    Given a\n");
        populate_large_chat(&mut app, 150);
        let sid = "bench-session-q".to_string();
        app.agent_mut().daemon_session_id = Some(sid.clone());
        app.agent_mut().status = AiStatus::Waiting;
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        // Production event-loop path: bounded daemon batch (128 max) with
        // StreamDelta coalescing + immediate non-blocking terminal input drain
        // BEFORE drawing, so user keystrokes paint in ONE single frame.
        let mut latencies = Vec::with_capacity(50);
        let mut measured_allocs = 0u64;
        let mut measured_bytes = 0u64;
        for trial in 0..50 {
            let mut daemon_q: VecDeque<teshi_agent_daemon::ClientNotification> = (0..500)
                .map(|k| {
                    teshi_agent_daemon::ClientNotification::Event(SequencedEvent {
                        seq: (trial * 500 + k) as u64,
                        event: DaemonEvent::StreamDelta {
                            session_id: sid.clone(),
                            is_reasoning: false,
                            delta: "token ".to_string(),
                        },
                    })
                })
                .collect();
            let mut input = SliceSource {
                events: VecDeque::from([Event::Key(KeyEvent::new(
                    if trial % 2 == 0 {
                        KeyCode::PageUp
                    } else {
                        KeyCode::PageDown
                    },
                    KeyModifiers::NONE,
                ))]),
            };
            let a0 = sample_alloc();
            let key_enqueued_at = Instant::now();
            // Bounded daemon batch (matches App::poll_daemon_events).
            let mut batch = Vec::with_capacity(App::MAX_DAEMON_EVENTS_PER_POLL);
            while batch.len() < App::MAX_DAEMON_EVENTS_PER_POLL {
                let Some(n) = daemon_q.pop_front() else {
                    break;
                };
                batch.push(n);
            }
            app.agent_has_backlog = !daemon_q.is_empty();
            let polled_change = app.apply_daemon_notification_batch(batch);
            let mut needs_redraw = polled_change;
            let mut hover_dirty = false;
            // Production input priority: drain ready user input before draw.
            crate::drain_terminal_events(
                &mut app,
                &mut input,
                Duration::ZERO,
                None,
                &mut needs_redraw,
                &mut hover_dirty,
            )
            .unwrap();
            if needs_redraw {
                profile.paint(&mut terminal, &mut app, key_enqueued_at, sample_alloc);
            }
            latencies.push(key_enqueued_at.elapsed().as_nanos() as u64);
            let a1 = sample_alloc();
            measured_allocs += a1.allocs.saturating_sub(a0.allocs);
            measured_bytes += a1.bytes.saturating_sub(a0.bytes);
            if trial % 10 == 9 {
                app.agent_mut().partial_response_mut().clear();
            }
        }
        results.push(summarize(
            "B1-lat: Key-to-paint under 500-delta daemon burst",
            latencies,
            measured_allocs,
            measured_bytes,
            "bounded+coalesced daemon + input-first single draw",
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // B2: Run Details API HTTP exchanges (150 exchanges x 4KB JSON)
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: Api\n  Scenario: Net\n    Given a\n");
        app.active_tab = MainTab::Explore;
        app.explore_focus = ColumnFocus::Details;
        app.explore_details_tab = RunDetailTab::Api;
        app.explore_details_tab_pinned = true;
        populate_large_run_details(&mut app, 2000, 150);
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(200);
        let a0 = sample_alloc();
        for i in 0..200 {
            let action = if i < 100 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "B2: Run Details API exchanges (150 req/res JSON)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            "150 exchanges x ~8KB JSON (collapsed)",
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // B2-exp: Run Details API with 30 expanded exchanges (8KB JSON each)
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: ApiExp\n  Scenario: Net\n    Given a\n");
        app.active_tab = MainTab::Explore;
        app.explore_focus = ColumnFocus::Details;
        app.explore_details_tab = RunDetailTab::Api;
        app.explore_details_tab_pinned = true;
        populate_large_run_details(&mut app, 2000, 150);
        for i in 0..30 {
            app.explore_details_expanded
                .insert(format!("ex-{i:04}"), u8::MAX);
        }
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(120);
        let a0 = sample_alloc();
        for i in 0..120 {
            let action = if i < 60 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "B2-exp: Run Details API (30 expanded x 8KB JSON)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            "150 exchanges, 30 expanded",
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A captured attachment can occupy a single JSON line. Alternate between
    // the first two headers so the same expanded response remains on screen.
    {
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: Capture\n  Scenario: Net\n    Given a\n");
        app.active_tab = MainTab::Explore;
        app.explore_focus = ColumnFocus::Details;
        app.explore_details_tab = RunDetailTab::Api;
        app.explore_details_tab_pinned = true;
        populate_capture(&mut app, 0, 16, true);
        app.explore_details_expanded
            .insert("ex-0000".into(), u8::MAX);
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        let cold = Instant::now();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();
        let first = cold.elapsed();
        let mut samples = Vec::with_capacity(100);
        let a0 = sample_alloc();
        for i in 0..100 {
            let t0 = Instant::now();
            app.handle_action(if i % 2 == 0 {
                Action::MoveDown
            } else {
                Action::MoveUp
            })
            .unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "B5: Captured JSON attachment",
            samples,
            a1.allocs - a0.allocs,
            a1.bytes - a0.bytes,
            format!("16 x 2MiB, first expanded, cold={first:?}"),
        ));
        profile.record(&mut results);

        // Time the command itself separately from the next render. Repeated
        // expansion must not copy the other captured request/response bodies.
        let mut toggles = Vec::with_capacity(50);
        let a0 = sample_alloc();
        for _ in 0..50 {
            let t = Instant::now();
            app.explore_detail_toggle();
            toggles.push(t.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "B6: Toggle selected exchange",
            toggles,
            a1.allocs - a0.allocs,
            a1.bytes - a0.bytes,
            "command only, 32MiB capture",
        ));
    }

    // B3: Streaming long continuous paragraph / code block (no \n\n)
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: LongStream\n  Scenario: S\n    Given a\n");
        populate_large_chat(&mut app, 100);
        let sid = "bench-session-long".to_string();
        app.agent_mut().daemon_session_id = Some(sid.clone());
        app.agent_mut().status = AiStatus::Waiting;
        app.agent_mut().task_started = Some(Instant::now());
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        app.apply_daemon_event(SequencedEvent {
            seq: 1,
            event: DaemonEvent::StreamDelta {
                session_id: sid.clone(),
                is_reasoning: false,
                delta: "```rust\n".to_string(),
            },
        });
        let mut samples = Vec::with_capacity(200);
        let a0 = sample_alloc();
        for i in 0..200 {
            let t0 = Instant::now();
            app.apply_daemon_event(SequencedEvent {
                seq: i as u64 + 2,
                event: DaemonEvent::StreamDelta {
                    session_id: sid.clone(),
                    is_reasoning: false,
                    delta: format!(
                        "    let metric_{i:03} = compute_latency_percentile(samples, {i});\n"
                    ),
                },
            });
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        let partial_bytes = app.agent().partial_response().len();
        results.push(summarize(
            "B3: Stream long code block (200 deltas, no \\n\\n)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("partial={partial_bytes}B"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // B4-lat: Key-to-paint under 5,000 runner log flood
    // ------------------------------------------------------------------
    {
        struct SliceSource(VecDeque<Event>);
        impl crate::TerminalEventSource for SliceSource {
            fn next_event(&mut self, _timeout: Duration) -> anyhow::Result<Option<Event>> {
                Ok(self.0.pop_front())
            }
        }
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: RunnerFlood\n  Scenario: Big\n    Given a step\n");
        app.active_tab = MainTab::Explore;
        app.explore_focus = ColumnFocus::Details;
        app.explore_details_tab = RunDetailTab::Logs;
        app.explore_details_tab_pinned = true;
        populate_large_run_details(&mut app, 100, 0);
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut latencies = Vec::with_capacity(25);
        let mut measured_allocs = 0u64;
        let mut measured_bytes = 0u64;
        for trial in 0..25 {
            let (tx, rx) = std::sync::mpsc::channel();
            for k in 0..5_000 {
                let _ = tx.send(crate::runner::RunEvent::Log {
                    step_id: None,
                    case_id: Some("case-01".to_string()),
                    message: format!(
                        "2026-12-25T14:00:00Z INFO runner::flood trial={trial} line={k:05}"
                    ),
                });
            }
            app.set_bench_runner_rx(rx);
            let mut input = SliceSource(VecDeque::from([Event::Key(KeyEvent::new(
                KeyCode::Down,
                KeyModifiers::NONE,
            ))]));
            let a0 = sample_alloc();
            let t0 = Instant::now();
            let polled = app.poll_runner_events();
            assert_eq!(app.explore_case_details[&(0, 0)].logs.len(), 200);
            let mut needs_redraw = polled;
            let mut hover_dirty = false;
            crate::drain_terminal_events(
                &mut app,
                &mut input,
                Duration::ZERO,
                None,
                &mut needs_redraw,
                &mut hover_dirty,
            )
            .unwrap();
            if needs_redraw {
                profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            }
            latencies.push(t0.elapsed().as_nanos() as u64);
            let a1 = sample_alloc();
            measured_allocs += a1.allocs.saturating_sub(a0.allocs);
            measured_bytes += a1.bytes.saturating_sub(a0.bytes);
            drop(tx);
            // Reset logs to keep each trial comparable.
            if let Some(d) = app.explore_case_details.get_mut(&(0, 0)) {
                d.logs.truncate(100);
            }
        }
        results.push(summarize(
            "B4-lat: Key-to-paint under 5k runner log flood",
            latencies,
            measured_allocs,
            measured_bytes,
            "5,000 queued RunEvent::Log + 1 key",
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // Standalone streaming uses a separate backend queue. Time the first
    // interactive paint, then consume the entire remainder before the next trial.
    {
        let (mut app, _p, _s) =
            make_app_with_feature("Feature: Local\n  Scenario: S\n    Given a\n");
        populate_large_chat(&mut app, 100);
        let mut terminal = new_terminal();
        let (tx, rx) = std::sync::mpsc::channel();
        app.agent_mut().backend = teshi_agent_runtime::backend::AgentBackendRuntime::new(
            teshi_agent::backend::AgentBackendKind::Native,
            8,
        );
        app.agent_mut()
            .backend
            .attach_model_event_receiver_for_tests(rx);
        app.agent_mut().backend.start().unwrap();
        app.agent_mut().status = AiStatus::Waiting;
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();
        let mut profile = FrameProfile::new();
        let mut samples = Vec::with_capacity(50);
        let mut measured = AllocSnapshot::default();
        for i in 0..50 {
            for _ in 0..5000 {
                tx.send(teshi_engine::llm::LlmEvent::Chunk {
                    content: "word ".into(),
                })
                .unwrap();
            }
            let a0 = sample_alloc();
            let ready = Instant::now();
            app.poll_llm_events();
            app.handle_action(if i % 2 == 0 {
                Action::AiScrollUp
            } else {
                Action::AiScrollDown
            })
            .unwrap();
            profile.paint(&mut terminal, &mut app, ready, sample_alloc);
            samples.push(ready.elapsed().as_nanos() as u64);
            let a1 = sample_alloc();
            measured.allocs += a1.allocs - a0.allocs;
            measured.bytes += a1.bytes - a0.bytes;
            for _ in 0..100 {
                if app.agent().partial_response().len() == 25_000 {
                    break;
                }
                app.poll_llm_events();
            }
            assert_eq!(app.agent().partial_response().len(), 25_000);
            app.agent_mut().partial_response_mut().clear();
        }
        results.push(summarize(
            "B7: Standalone 5k chunks + scroll",
            samples,
            measured.allocs,
            measured.bytes,
            "first paint, drain checked between trials",
        ));
        profile.record(&mut results);
    }

    // A6: MindMap Expanded Tree nav (300 keys, ~2,000 visible nodes)
    // ------------------------------------------------------------------
    {
        let src = build_large_feature_source(400, 4); // 400 scenarios x 4 steps = ~2000 nodes
        let (mut app, _p, _s) = make_app_with_feature(&src);
        app.active_tab = MainTab::MindMap;
        app.mindmap_ai_panel_visible = false;
        // Expand root and all top-level/intermediate nodes so ~2,000 nodes are visible!
        let paths: Vec<Vec<String>> = app.mindmap_index.node_paths.values().cloned().collect();
        for p in paths {
            app.tree_state.open(p);
        }
        let visible_nodes = app.tree_state.flatten(&app.mindmap_index.items).len();
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(200);
        let a0 = sample_alloc();
        for i in 0..200 {
            let action = if i < 100 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A6: MindMap EXPANDED tree nav (200 keys, 2k rows)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("visible_nodes={visible_nodes}"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A7: Gherkin Editor Insert typing (50 chars in 10k-line file)
    // ------------------------------------------------------------------
    {
        let src = build_large_feature_source(400, 22); // ~10,000 lines
        let line_count = src.lines().count();
        let (mut app, _p, _s) = make_app_with_feature(&src);
        app.active_tab = MainTab::Explore;
        app.explore_edit_mode = true;
        app.step_input_active = true;
        app.explore_focus = ColumnFocus::Step;
        app.cursor_row = line_count.saturating_sub(1500);
        app.scroll_row = app.cursor_row.saturating_sub(10);
        app.cursor_col = 10;
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(50);
        let a0 = sample_alloc();
        for i in 0..50 {
            let ch = (b'a' + (i % 26) as u8) as char;
            let t0 = Instant::now();
            app.handle_action(Action::Insert(ch)).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A7: Gherkin Editor Insert typing (50 chars, 10k ln)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("lines={line_count}"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A8: Requirements Editor Insert typing (50 chars in 10k-line doc)
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) = make_app_with_feature("Feature: Req\n  Scenario: S\n    Given a\n");
        app.active_tab = MainTab::Requirements;
        app.authoring_ui.focus = crate::authoring_tab::RequirementsFocus::Editor;
        app.authoring_ui.editor_mode = crate::authoring_tab::RequirementsEditorMode::Insert;
        let doc = build_large_markdown_doc(850); // ~10,000+ lines
        let line_count = doc.lines().count();
        app.authoring_ui.buffer = crate::editor_buffer::EditorBuffer::from_string(doc);
        app.authoring_ui.cursor_row = line_count / 2;
        app.authoring_ui.cursor_col = 4;
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(50);
        let a0 = sample_alloc();
        for i in 0..50 {
            let ch = (b'a' + (i % 26) as u8) as char;
            let t0 = Instant::now();
            app.handle_action(Action::Insert(ch)).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A8: Requirements Editor Insert typing (50ch, 10k)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("lines={line_count}"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A9: Requirements Editor Browse scroll (500 keys, 10k-line doc)
    // ------------------------------------------------------------------
    {
        let (mut app, _p, _s) = make_app_with_feature("Feature: Req\n  Scenario: S\n    Given a\n");
        app.active_tab = MainTab::Requirements;
        app.authoring_ui.focus = crate::authoring_tab::RequirementsFocus::Editor;
        app.authoring_ui.editor_mode = crate::authoring_tab::RequirementsEditorMode::Browse;
        let doc = build_large_markdown_doc(850);
        let line_count = doc.lines().count();
        app.authoring_ui.buffer = crate::editor_buffer::EditorBuffer::from_string(doc);
        app.authoring_ui.cursor_row = line_count.saturating_sub(1500);
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(500);
        let a0 = sample_alloc();
        for i in 0..500 {
            let action = if i < 250 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A9: Requirements Editor Browse scroll (500k, 10k)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!("lines={line_count}"),
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // A10: Explore Scenarios rapid nav (500 keys, 500 scenarios)
    // ------------------------------------------------------------------
    {
        let src = build_large_feature_source(500, 3);
        let (mut app, _p, _s) = make_app_with_feature(&src);
        app.active_tab = MainTab::Explore;
        app.explore_focus = ColumnFocus::Scenario;
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(500);
        let a0 = sample_alloc();
        for i in 0..500 {
            let action = if i < 250 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "A10: Explore Scenarios nav (500 keys, 500 scens)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            "500 scenarios",
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // C6: MindMap Tree large hierarchy (2,000+ nodes)
    // ------------------------------------------------------------------
    {
        let src = build_large_feature_source(400, 4); // 400 scenarios + 1600 steps = 2000+ nodes
        let (mut app, _p, _s) = make_app_with_feature(&src);
        app.active_tab = MainTab::MindMap;
        app.mindmap_ai_panel_visible = false;
        let mut terminal = new_terminal();
        let mut profile = FrameProfile::new();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut samples = Vec::with_capacity(300);
        let a0 = sample_alloc();
        for i in 0..300 {
            let action = if i < 150 {
                Action::MoveDown
            } else {
                Action::MoveUp
            };
            let t0 = Instant::now();
            app.handle_action(action).unwrap();
            profile.paint(&mut terminal, &mut app, t0, sample_alloc);
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "C6: MindMap Tree nav (300 keys, 2k+ nodes)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            "400 scenarios / 2000+ nodes",
        ));
        profile.record(&mut results);
    }

    // ------------------------------------------------------------------
    // D1: Event loop unnecessary redraws & idle wakeups audit (production)
    // ------------------------------------------------------------------
    {
        struct QueueSource(VecDeque<Event>);
        impl crate::TerminalEventSource for QueueSource {
            fn next_event(&mut self, _timeout: Duration) -> anyhow::Result<Option<Event>> {
                Ok(self.0.pop_front())
            }
        }

        let (mut app, _p, _s) =
            make_app_with_feature("Feature: Loop\n  Scenario: S\n    Given a\n");
        app.active_tab = MainTab::Ai;
        populate_large_chat(&mut app, 40);
        let mut terminal = new_terminal();
        terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();

        let mut release_redraws = 0usize;
        let mut samples = Vec::with_capacity(200);
        let a0 = sample_alloc();
        for _ in 0..200 {
            let mut src = QueueSource(VecDeque::from([Event::Key(KeyEvent {
                code: KeyCode::Down,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Release,
                state: KeyEventState::NONE,
            })]));
            let mut needs_redraw = false;
            let mut hover_dirty = false;
            let t0 = Instant::now();
            crate::drain_terminal_events(
                &mut app,
                &mut src,
                Duration::ZERO,
                None,
                &mut needs_redraw,
                &mut hover_dirty,
            )
            .unwrap();
            if needs_redraw {
                terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();
                release_redraws += 1;
            }
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();

        // Let any startup background git-status probe settle so we measure steady-state idle.
        let settle_deadline = Instant::now() + Duration::from_millis(500);
        while app.has_pending_timers() && Instant::now() < settle_deadline {
            app.poll_git_status();
            app.poll_status_message_expiry();
            std::thread::sleep(Duration::from_millis(2));
        }
        let (_tx, rx) = std::sync::mpsc::channel::<Event>();
        let idle_start = Instant::now();
        let mut idle_wakes = 0;
        while idle_start.elapsed() < Duration::from_secs(2) {
            let idle_wait = crate::compute_event_wait(
                &app,
                false,
                false,
                false,
                Instant::now(),
                Duration::from_millis(33),
            );
            assert_eq!(
                rx.recv_timeout(idle_wait),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            );
            idle_wakes += 1;
        }

        // 200 ScrollUp events in one burst -> coalesced into 1 batched scroll!
        let rect = app.chat_history_rect.expect("chat history rect");
        // Repeated wheel bursts at the live edge leave the viewport unchanged.
        let mut redundant = 0;
        let mut times = Vec::with_capacity(200);
        let start = sample_alloc();
        for _ in 0..200 {
            let wheel = Event::Mouse(MouseEvent {
                kind: MouseEventKind::ScrollDown,
                column: rect.x + 2,
                row: rect.y + 2,
                modifiers: KeyModifiers::NONE,
            });
            let mut src = QueueSource(VecDeque::from([wheel.clone(), wheel]));
            let mut redraw = false;
            let mut hover = false;
            let t = Instant::now();
            crate::drain_terminal_events(
                &mut app,
                &mut src,
                Duration::ZERO,
                None,
                &mut redraw,
                &mut hover,
            )
            .unwrap();
            if redraw || hover {
                redundant += 1;
                terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();
            }
            times.push(t.elapsed().as_nanos() as u64);
        }
        let end = sample_alloc();
        results.push(summarize(
            "D3: Wheel at chat tail",
            times,
            end.allocs - start.allocs,
            end.bytes - start.bytes,
            format!("redraws={redundant}/200"),
        ));
        let mut scroll_src = QueueSource(
            (0..200)
                .map(|_| {
                    Event::Mouse(MouseEvent {
                        kind: MouseEventKind::ScrollUp,
                        column: rect.x + 2,
                        row: rect.y + 2,
                        modifiers: KeyModifiers::NONE,
                    })
                })
                .collect(),
        );
        let mut scroll_redraw = false;
        let mut scroll_hover = false;
        let scroll_t0 = Instant::now();
        crate::drain_terminal_events(
            &mut app,
            &mut scroll_src,
            Duration::ZERO,
            None,
            &mut scroll_redraw,
            &mut scroll_hover,
        )
        .unwrap();
        let scroll_burst_us = scroll_t0.elapsed().as_nanos() as f64 / 1_000.0;

        results.push(summarize(
            "D1: Idle/Release unnecessary redraws (200 releases)",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            format!(
                "wasted_release_redraws={release_redraws}/200, idle_timeouts_2s={idle_wakes}, 200-scroll-burst={scroll_burst_us:.1}us"
            ),
        ));

        // D2: Mouse hover over non-interactive chat space (200 Moved events)
        let mut hover_redraws = 0usize;
        let mut d2_samples = Vec::with_capacity(200);
        let d2_a0 = sample_alloc();
        for i in 0..200u16 {
            let col = rect.x + 4 + (i % 20);
            let row = rect.y + 4 + ((i / 20) % 10);
            let mut src = QueueSource(VecDeque::from([Event::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column: col,
                row,
                modifiers: KeyModifiers::NONE,
            })]));
            let mut needs_redraw = false;
            let mut hover_dirty = false;
            let t0 = Instant::now();
            crate::drain_terminal_events(
                &mut app,
                &mut src,
                Duration::ZERO,
                None,
                &mut needs_redraw,
                &mut hover_dirty,
            )
            .unwrap();
            if needs_redraw || hover_dirty {
                terminal.draw(|f| crate::ui::render(f, &mut app)).unwrap();
                hover_redraws += 1;
            }
            d2_samples.push(t0.elapsed().as_nanos() as u64);
        }
        let d2_a1 = sample_alloc();
        results.push(summarize(
            "D2: Idle mouse hover over non-interactive space",
            d2_samples,
            d2_a1.allocs.saturating_sub(d2_a0.allocs),
            d2_a1.bytes.saturating_sub(d2_a0.bytes),
            format!("hover_redraws={hover_redraws}/200"),
        ));
    }

    // ------------------------------------------------------------------
    // P0: Bare Ratatui 120x40 TestBackend draw floor (no app logic)
    // ------------------------------------------------------------------
    {
        use ratatui::style::Style;
        use ratatui::widgets::Block;
        let mut terminal = new_terminal();
        terminal
            .draw(|f| {
                f.render_widget(Block::default().style(Style::default()), f.area());
            })
            .unwrap();
        let mut samples = Vec::with_capacity(500);
        let a0 = sample_alloc();
        for _ in 0..500 {
            let t0 = Instant::now();
            terminal
                .draw(|f| {
                    f.render_widget(Block::default().style(Style::default()), f.area());
                })
                .unwrap();
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "P0: Bare Ratatui 120x40 TestBackend draw floor",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            "unchanged 4800 cells (Terminal::draw + Buffer::diff)",
        ));
    }

    // ------------------------------------------------------------------
    // P0-scroll: Bare Ratatui 120x40 full-screen scroll diff floor
    // ------------------------------------------------------------------
    {
        use ratatui::style::Style;
        let mut terminal = new_terminal();
        let row_a = "A".repeat(120);
        let row_b = "B".repeat(120);
        terminal
            .draw(|f| {
                let buf = f.buffer_mut();
                for y in 0..40u16 {
                    buf.set_string(0, y, &row_a, Style::default());
                }
            })
            .unwrap();
        let mut samples = Vec::with_capacity(500);
        let a0 = sample_alloc();
        for i in 0..500 {
            let row = if i % 2 == 0 { &row_b } else { &row_a };
            let t0 = Instant::now();
            terminal
                .draw(|f| {
                    let buf = f.buffer_mut();
                    for y in 0..40u16 {
                        buf.set_string(0, y, row, Style::default());
                    }
                })
                .unwrap();
            samples.push(t0.elapsed().as_nanos() as u64);
        }
        let a1 = sample_alloc();
        results.push(summarize(
            "P0-scroll: Bare Ratatui 120x40 full-scroll floor",
            samples,
            a1.allocs.saturating_sub(a0.allocs),
            a1.bytes.saturating_sub(a0.bytes),
            "4800 changed cells/frame (Ratatui physical ceiling)",
        ));
    }

    results
}
