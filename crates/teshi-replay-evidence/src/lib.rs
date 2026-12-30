//! Project-scoped, durable replay events and screenshot evidence.

use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use teshi_core::replay_evidence::EvidenceTracker;

/// Persisted run identity and incremental events shared by CLI and GPUI hosts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayRunSnapshot {
    /// Schema version; older manifests remain readable.
    #[serde(default)]
    pub schema_version: u32,
    /// Opaque run identifier; never a caller-supplied filesystem path.
    pub id: String,
    /// UTC creation time.
    pub started_at: String,
    /// Running or terminal outcome, including partial, blocked and interrupted runs.
    pub status: String,
    /// Original execution outcome, independent of evidence completeness.
    #[serde(default)]
    pub test_status: String,
    /// Combined execution and evidence acceptance.
    #[serde(default)]
    pub acceptance_status: String,
    /// Per-execution screenshot coverage.
    #[serde(default)]
    pub evidence: teshi_core::replay_evidence::EvidenceSummary,
    /// Complete, incomplete, or explicitly not applicable visual evidence.
    #[serde(default)]
    pub evidence_status: String,
    /// Build of the runner; target identity is recorded separately in events.
    #[serde(default)]
    pub runner_version: Value,
    /// Caller-supplied target version, or an explicit explanation when unknown.
    #[serde(default)]
    pub target_version: Value,
    /// Events retain step identity and capture outcomes, including failures.
    pub events: Vec<Value>,
}

impl ReplayRunSnapshot {
    /// Whether a passing run must be rejected because required evidence is missing.
    ///
    /// Failed, blocked, partial, manual, unbound, and interrupted runs keep their
    /// own outcome; only an otherwise successful run depends on evidence.
    pub fn rejected(&self) -> bool {
        self.test_status == "passed" && self.acceptance_status != "passed"
    }
}

/// Lightweight, index-friendly summary persisted alongside `run.json`.
///
/// Readers use `summary.json` to build capture markers and the
/// `(feature, scenario) -> run_id` inverted index without decoding full event logs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplayRunSummary {
    /// Schema version copied from the run manifest.
    #[serde(default)]
    pub schema_version: u32,
    /// Opaque run identifier.
    pub id: String,
    /// UTC creation time.
    pub started_at: String,
    /// Running or terminal outcome.
    #[serde(default)]
    pub status: String,
    /// Per-scenario (or per-`step_line` when scenario name is missing) capture counts.
    #[serde(default)]
    pub scenarios: Vec<ReplayRunScenarioSummary>,
}

/// Capture summary for one scenario (or unresolved step line) inside a run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplayRunScenarioSummary {
    /// Feature path as recorded by the runner.
    pub feature: String,
    /// Scenario name when recorded; empty when callers must resolve via `step_line`.
    #[serde(default)]
    pub scenario: String,
    /// Step line used to resolve `scenario` when `scenario` is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_line: Option<u64>,
    /// Number of available step screenshots in this run.
    #[serde(default)]
    pub capture_count: usize,
    /// Per-step available screenshot counts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_counts: Vec<(String, usize)>,
}

/// Builds a [`ReplayRunSummary`] from a full [`ReplayRunSnapshot`].
pub fn summarize_run_snapshot(snapshot: &ReplayRunSnapshot) -> ReplayRunSummary {
    use std::collections::HashMap;

    let mut features_by_case: HashMap<&str, (&str, &str, Option<u64>)> = HashMap::new();
    for event in &snapshot.events {
        let kind = event["type"].as_str().unwrap_or_default();
        if !matches!(kind, "step_screenshot" | "planned_step") {
            continue;
        }
        let Some(case_id) = event["case_id"].as_str() else {
            continue;
        };
        let feature = event["feature"].as_str().unwrap_or_default();
        if feature.is_empty() {
            continue;
        }
        let scenario = event["scenario"].as_str().unwrap_or_default();
        let step_line = event["step_line"].as_u64();
        features_by_case
            .entry(case_id)
            .or_insert((feature, scenario, step_line));
    }

    let mut entries: HashMap<(String, String, Option<u64>), ReplayRunScenarioSummary> =
        HashMap::new();
    for event in &snapshot.events {
        let kind = event["type"].as_str().unwrap_or_default();
        if kind == "start_case" {
            let mut feature = event["feature"].as_str().unwrap_or_default();
            let mut scenario = event["name"].as_str().unwrap_or_default();
            let mut step_line = None;
            if let Some((known_feature, known_scenario, known_line)) = event["case_id"]
                .as_str()
                .and_then(|id| features_by_case.get(id).copied())
            {
                if feature.is_empty() {
                    feature = known_feature;
                }
                if scenario.is_empty() {
                    scenario = known_scenario;
                    if scenario.is_empty() {
                        step_line = known_line;
                    }
                }
            }
            if !scenario.is_empty() || (!feature.is_empty() && step_line.is_some()) {
                let key = (feature.to_string(), scenario.to_string(), step_line);
                entries
                    .entry(key)
                    .or_insert_with(|| ReplayRunScenarioSummary {
                        feature: feature.to_string(),
                        scenario: scenario.to_string(),
                        step_line,
                        capture_count: 0,
                        step_counts: Vec::new(),
                    });
            }
            continue;
        }
        if kind != "step_screenshot" || event["capture_status"] != "available" {
            continue;
        }
        let feature = event["feature"].as_str().unwrap_or_default();
        if feature.is_empty() {
            continue;
        }
        let scenario = event["scenario"].as_str().unwrap_or_default();
        let step_line = if scenario.is_empty() {
            event["step_line"].as_u64()
        } else {
            None
        };
        let key = (feature.to_string(), scenario.to_string(), step_line);
        let entry = entries
            .entry(key)
            .or_insert_with(|| ReplayRunScenarioSummary {
                feature: feature.to_string(),
                scenario: scenario.to_string(),
                step_line,
                capture_count: 0,
                step_counts: Vec::new(),
            });
        entry.capture_count += 1;
        let step = event["step_text"].as_str().unwrap_or_default().trim();
        if !step.is_empty() {
            match entry.step_counts.iter_mut().find(|(text, _)| text == step) {
                Some((_, count)) => *count += 1,
                None => entry.step_counts.push((step.to_string(), 1)),
            }
        }
    }

    let mut scenarios: Vec<ReplayRunScenarioSummary> = entries.into_values().collect();
    scenarios.sort_by(|a, b| {
        a.feature
            .cmp(&b.feature)
            .then_with(|| a.scenario.cmp(&b.scenario))
            .then_with(|| a.step_line.cmp(&b.step_line))
    });
    ReplayRunSummary {
        schema_version: snapshot.schema_version,
        id: snapshot.id.clone(),
        started_at: snapshot.started_at.clone(),
        status: snapshot.status.clone(),
        scenarios,
    }
}

/// Single writer for one immutable run directory.
pub struct ReplayEvidenceRun {
    directory: PathBuf,
    snapshot: ReplayRunSnapshot,
    tracker: EvidenceTracker,
    journal: Journal,
    last_save: Instant,
    _owner: fs::File,
}

enum Journal {
    Disabled,
    Streaming(fs::File),
    // A partial line may follow valid events newer than the last checkpoint.
    AwaitingCheckpoint,
}

/// New runs and all associated payloads are written here.
pub const RUN_ROOT: &str = ".teshi/runs";
/// Older UUID runs and the original flat screenshot index are read only.
pub const LEGACY_ROOT: &str = ".teshi/logs/replay-screenshots";

/// Join a `/`-separated relative path one segment at a time.
///
/// Windows verbatim (`\\?\`) paths do not normalize `/` to `\`, and
/// `Path::components` only splits them on `\`. Pushing each segment avoids
/// mixed separators when combining canonical paths with protocol constants.
pub fn join_relative(base: &Path, relative: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    for segment in relative.split('/').filter(|segment| !segment.is_empty()) {
        path.push(segment);
    }
    path
}

fn root(project: &Path) -> PathBuf {
    join_relative(project, RUN_ROOT)
}

/// Prefer the current store when both directories contain the same identity.
pub fn history_root(project: &Path, id: &str) -> PathBuf {
    let current = root(project);
    let legacy = join_relative(project, LEGACY_ROOT);
    if id == "legacy" || (!current.join(id).exists() && legacy.join(id).exists()) {
        legacy
    } else {
        current
    }
}

/// Enumerate both stores once. Never follow a run directory symlink.
pub fn history_entries(project: &Path) -> impl Iterator<Item = fs::DirEntry> + '_ {
    let mut seen = std::collections::HashSet::new();
    [RUN_ROOT, LEGACY_ROOT]
        .into_iter()
        .filter_map(|name| checked_root(project, name).ok())
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .filter(move |e| e.file_type().is_ok_and(|ty| ty.is_dir()) && seen.insert(e.file_name()))
}

/// Whether an explicit teardown action requires its last frame before execution.
/// Clicks that happen to close a window must be identified by their binding.
pub fn capture_before_action(action: &str) -> bool {
    matches!(
        action,
        "close" | "close_tab" | "close_window" | "quit" | "exit" | "terminate" | "expect_exit"
    )
}

/// UTC wall-clock capture time shared by runner adapters.
pub fn capture_timestamp() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn checked_root(project: &Path, name: &str) -> Result<PathBuf> {
    let project = project.canonicalize()?;
    let expected = join_relative(&project, name);
    let managed = expected
        .canonicalize()
        .context("replay history unavailable")?;
    anyhow::ensure!(managed == expected, "replay history is outside its project");
    Ok(managed)
}

fn run_directory(project: &Path, id: &str) -> Result<PathBuf> {
    if id == "legacy" {
        return checked_root(project, LEGACY_ROOT);
    }
    let parsed = uuid::Uuid::parse_str(id).context("invalid replay run id")?;
    anyhow::ensure!(parsed.to_string() == id, "invalid replay run id");
    let name = if history_root(project, id) == root(project) {
        RUN_ROOT
    } else {
        LEGACY_ROOT
    };
    let managed = checked_root(project, name)?;
    let expected = managed.join(id);
    let directory = expected.canonicalize().context("replay run unavailable")?;
    anyhow::ensure!(directory == expected, "replay run is outside its project");
    Ok(directory)
}

/// Resolve a public section file strictly within its owning run.
///
/// # Errors
/// Rejects non-UUID run IDs, absolute paths, traversal, links and non-regular files.
pub fn section_file(project: &Path, id: &str, relative: &str) -> Result<PathBuf> {
    anyhow::ensure!(
        id != "legacy" && teshi_core::evidence::valid_source_path(relative),
        "invalid evidence path"
    );
    let dir = run_directory(project, id)?;
    let path = join_relative(&dir, relative);
    let resolved = path.canonicalize().context("evidence file unavailable")?;
    anyhow::ensure!(
        resolved == path && resolved.starts_with(&dir) && resolved.is_file(),
        "invalid evidence file"
    );
    Ok(resolved)
}

/// Read a bounded UTF-8 section on demand, including when replaying a finished run.
///
/// # Errors
/// Returns an error for missing, unsafe, oversized or non-text payloads.
pub fn read_section(project: &Path, id: &str, relative: &str) -> Result<String> {
    use std::io::Read;
    const LIMIT: u64 = 8 * 1024 * 1024;
    let file = fs::File::open(section_file(project, id, relative)?)?;
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text)?;
    anyhow::ensure!(text.len() as u64 <= LIMIT, "section exceeds 8 MiB");
    Ok(text)
}

impl ReplayEvidenceRun {
    /// Create an isolated run without replacing earlier evidence.
    ///
    /// # Errors
    /// Returns an error when the evidence directory or initial manifest cannot be written.
    pub fn create(project: &Path) -> Result<Self> {
        let snapshot = ReplayRunSnapshot {
            schema_version: 2,
            id: uuid::Uuid::new_v4().to_string(),
            started_at: chrono::Utc::now().to_rfc3339(),
            status: "running".into(),
            test_status: "running".into(),
            acceptance_status: "running".into(),
            evidence: Default::default(),
            evidence_status: "complete".into(),
            runner_version: serde_json::to_value(teshi_core::version::build_identity())?,
            target_version: json!({"status":"unknown","reason":"target_version_not_reported"}),
            events: Vec::new(),
        };
        fs::create_dir_all(root(project))?;
        let directory = checked_root(project, RUN_ROOT)?.join(&snapshot.id);
        fs::create_dir(&directory)?;
        let owner = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(directory.join("owner.lock"))?;
        owner.lock()?;
        let run = Self {
            directory,
            snapshot,
            tracker: EvidenceTracker::default(),
            journal: Journal::Disabled,
            last_save: Instant::now(),
            _owner: owner,
        };
        run.save()?;
        Ok(run)
    }

    /// Create a run with an append-only journal for high-volume external events.
    /// Readers merge its tail with the latest snapshot until completion.
    ///
    /// # Errors
    /// Returns an error when the run or journal cannot be created.
    pub fn create_streaming(project: &Path) -> Result<Self> {
        let mut run = Self::create(project)?;
        run.journal =
            Journal::Streaming(fs::File::create_new(run.directory.join("events.ndjson"))?);
        Ok(run)
    }

    /// Publish the full execution plan before handing control to the runner.
    ///
    /// # Errors
    /// Returns an error when either snapshot cannot be written.
    pub fn checkpoint(&mut self) -> Result<()> {
        self.save()?;
        if matches!(self.journal, Journal::AwaitingCheckpoint) {
            self.close_journal();
        }
        self.last_save = Instant::now();
        Ok(())
    }

    /// Run identifier for polling and history selection.
    pub fn id(&self) -> &str {
        &self.snapshot.id
    }

    /// Directory in which this run stores its images.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn save(&self) -> Result<()> {
        write_atomic(&self.directory.join("run.json"), &self.snapshot)?;
        write_atomic(
            &self.directory.join("summary.json"),
            &summarize_run_snapshot(&self.snapshot),
        )
    }

    /// Persist an event before exposing it to observers.
    ///
    /// # Errors
    /// Returns an error when the incremental manifest cannot be published.
    pub fn record(&mut self, mut event: Value) -> Result<()> {
        if event["type"] == "evidence" {
            anyhow::ensure!(
                teshi_core::evidence::RunnerEvidence::from_event(&event).is_some(),
                "invalid evidence event"
            );
        }
        if event["type"] == "target_identity" {
            self.snapshot.target_version = event.clone();
        }
        if event["type"] == "step_screenshot"
            && event["capture_status"] == "not_applicable"
            && self.tracker.requires_capture(&event)
        {
            event["capture_status"] = json!("failed");
            event["message"] = json!("required_ui_capture_cannot_be_not_applicable");
        }
        if event["type"] == "step_screenshot" && event["capture_status"] == "available" {
            match validate_capture_files(&self.directory, &event) {
                Ok((width, height, format)) => {
                    event["width"] = json!(width);
                    event["height"] = json!(height);
                    event["format"] = json!(format);
                }
                Err(error) => {
                    event["capture_status"] = json!("failed");
                    event["message"] = json!(error.to_string());
                }
            }
        }
        if event["step_id"].is_string() {
            if event["attempt"].is_null() {
                event["attempt"] = json!(1);
            }
            event["recorded_at"] = json!(chrono::Utc::now().to_rfc3339());
            if event["type"] == "step_screenshot"
                && event["capture_status"] != "available"
                && event["message"].is_null()
            {
                event["message"] = json!(if event["capture_status"] == "not_applicable" {
                    "nonvisual_step"
                } else {
                    "capture_unavailable"
                });
            }
        }
        if matches!(
            event["type"].as_str(),
            Some("case_passed" | "case_failed" | "case_blocked" | "end_example")
        ) {
            let case = event["case_id"].as_str().unwrap_or_default();
            let case = if event["type"] == "end_example" {
                format!("{case}:example-{}", event["example_line"])
            } else {
                case.to_string()
            };
            let counts = self.tracker.case_summary(&case);
            let test = if event["type"] == "case_passed" || event["status"] == "passed" {
                "passed"
            } else if event["type"] == "case_blocked" {
                "blocked"
            } else {
                "failed"
            };
            event["test_status"] = json!(test);
            event["evidence_status"] = json!(counts.status());
            event["acceptance_status"] = json!(counts.acceptance(test));
            event["evidence"] = json!(counts);
        }
        if event["type"] == "end_run" {
            self.snapshot.status = if let Some(status) = event["status"].as_str().filter(|status| {
                matches!(
                    *status,
                    "passed"
                        | "failed"
                        | "partial"
                        | "blocked"
                        | "manual"
                        | "unbound"
                        | "interrupted"
                )
            }) {
                status
            } else if event["failed"].as_u64().unwrap_or(0) > 0 {
                "failed"
            } else if event["blocked"].as_u64().unwrap_or(0) > 0 {
                // Unavailable targets never count as a pass, but stay
                // distinguishable from assertion failures.
                "blocked"
            } else {
                "passed"
            }
            .into();
            self.snapshot.test_status = self.snapshot.status.clone();
        }
        if event["type"] == "end_run" {
            self.finalize_missing();
        }
        let running = self.snapshot.test_status == "running";
        if running {
            if let Journal::Streaming(file) = &mut self.journal {
                // One complete line per normalized event. An interrupted last
                // write can be discarded without losing earlier results.
                let mut line = serde_json::to_vec(&event)?;
                line.push(b'\n');
                if file.write_all(&line).is_err() {
                    // Never append to a torn line. Persist this event and all
                    // subsequent events directly in the snapshot instead.
                    self.journal = Journal::AwaitingCheckpoint;
                }
            }
        }
        self.tracker.record(&event);
        self.snapshot.events.push(event);
        self.refresh();
        if !running
            || !matches!(self.journal, Journal::Streaming(_))
            || self.last_save.elapsed() >= Duration::from_secs(1)
        {
            self.checkpoint()?;
        }
        if !running {
            // Only retire the journal once the terminal snapshot is durable.
            self.close_journal();
            let index_path = self.directory.join("index.json");
            if index_path.is_file() {
                let mut index: Value = serde_json::from_slice(&fs::read(&index_path)?)?;
                index["test_status"] = json!(self.snapshot.test_status);
                index["status"] = json!(self.snapshot.acceptance_status);
                index["evidence"] = json!(self.snapshot.evidence);
                write_atomic(&index_path, &index)?;
            }
        }
        Ok(())
    }

    fn close_journal(&mut self) {
        if !matches!(self.journal, Journal::Disabled) {
            self.journal = Journal::Disabled;
            let _ = fs::remove_file(self.directory.join("events.ndjson"));
        }
    }

    fn finalize_missing(&mut self) {
        let missing = timestamped_missing_captures(&self.snapshot.events);
        for event in &missing {
            self.tracker.record(event);
        }
        self.snapshot.events.extend(missing);
    }

    fn refresh(&mut self) {
        self.snapshot.evidence = self.tracker.summary().clone();
        self.snapshot.acceptance_status = self
            .snapshot
            .evidence
            .acceptance(&self.snapshot.test_status)
            .into();
        self.snapshot.status = self.snapshot.acceptance_status.clone();
        self.snapshot.evidence_status = self.snapshot.evidence.status().into();
    }

    /// Current durable execution and evidence results.
    pub fn snapshot(&self) -> &ReplayRunSnapshot {
        &self.snapshot
    }

    /// Fail acceptance when assertions passed but required evidence is incomplete.
    ///
    /// # Errors
    /// Returns an error for missing, failed, or unexecuted required captures on a
    /// run whose tests passed.
    pub fn ensure_accepted(&self) -> Result<()> {
        anyhow::ensure!(
            !self.snapshot.rejected(),
            "replay acceptance {} (tests: {}, evidence: {:?})",
            self.snapshot.acceptance_status,
            self.snapshot.test_status,
            self.snapshot.evidence
        );
        Ok(())
    }

    /// Copy a captured image and publish its step association immediately.
    ///
    /// # Errors
    /// Returns an error for empty/oversized captures or failed persistence.
    pub fn screenshot(&mut self, bytes: &[u8], mut metadata: Value) -> Result<Value> {
        anyhow::ensure!(
            !bytes.is_empty() && bytes.len() <= 16 * 1024 * 1024,
            "invalid screenshot size"
        );
        validate_replay_image(bytes)?;
        let extension = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else {
            "jpg"
        };
        let filename = format!("{}.{}", uuid::Uuid::new_v4(), extension);
        fs::write(self.directory.join(&filename), bytes)?;
        metadata["type"] = json!("step_screenshot");
        if metadata["capture_status"] != "failed" {
            metadata["capture_status"] = json!("available");
        }
        metadata["screenshot_file"] = json!(filename);
        metadata["captured_at"] = json!(chrono::Utc::now().to_rfc3339());
        self.record(metadata)?;
        self.snapshot
            .events
            .last()
            .cloned()
            .context("capture record missing")
    }
}

impl Drop for ReplayEvidenceRun {
    fn drop(&mut self) {
        // Early returns and unwinding must not leave failed runs looking active.
        if self.snapshot.status == "running" {
            self.snapshot.status = "interrupted".into();
            self.snapshot.test_status = "interrupted".into();
            self.finalize_missing();
            self.refresh();
            if self.save().is_ok() {
                self.close_journal();
            }
        }
    }
}

fn timestamped_missing_captures(events: &[Value]) -> Vec<Value> {
    let mut missing = teshi_core::replay_evidence::missing_capture_rows(events);
    for event in &mut missing {
        event["recorded_at"] = json!(capture_timestamp());
    }
    missing
}

// Each streaming checkpoint contains an exact prefix of the journal. Terminal
// snapshots also include synthesized missing captures and need no journal.
fn read_tail(path: &Path, snapshot: &mut ReplayRunSnapshot) -> Result<()> {
    let journal = path.with_file_name("events.ndjson");
    let metadata = match journal.symlink_metadata() {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(metadata.is_file(), "invalid replay journal");
    let file = match fs::File::open(journal) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let prefix = snapshot.events.len();
    for index in 0.. {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
            break;
        }
        if index >= prefix {
            let event: Value = serde_json::from_slice(&line)?;
            if event["type"] == "target_identity" {
                snapshot.target_version = event.clone();
            }
            snapshot.events.push(event);
        }
    }
    Ok(())
}

fn public_event(event: &Value) -> bool {
    event["type"] != "evidence" || teshi_core::evidence::RunnerEvidence::from_event(event).is_some()
}

/// Read a run from the selected project using its opaque identifier.
///
/// # Errors
/// Returns an error for invalid IDs, escaped paths, or unreadable manifests.
pub fn load_replay_run(project: &Path, id: &str) -> Result<ReplayRunSnapshot> {
    if id == "legacy" {
        let directory = checked_root(project, LEGACY_ROOT)?;
        let index = directory.join("index.json").canonicalize()?;
        anyhow::ensure!(
            index.parent() == Some(directory.as_path()),
            "legacy index escaped its project"
        );
        let index: Value = serde_json::from_slice(&fs::read(index)?)?;
        let mut events = vec![
            json!({"type":"start_case", "case_id":"legacy", "feature":index["feature"], "name":index["feature"]}),
        ];
        for step in index["steps"].as_array().into_iter().flatten() {
            anyhow::ensure!(step.is_object(), "legacy screenshot entry is invalid");
            let mut event = step.clone();
            event["type"] = json!("step_screenshot");
            event["case_id"] = json!("legacy");
            event["step_id"] = json!(format!("legacy:L{}", step["step_line"]));
            event["feature"] = index["feature"].clone();
            event["capture_status"] = json!("available");
            event["status"] = json!("unknown");
            events.push(event);
        }
        return Ok(ReplayRunSnapshot {
            schema_version: 0,
            test_status: "unknown".into(),
            acceptance_status: "unknown".into(),
            evidence: teshi_core::replay_evidence::summarize(&events, None),
            evidence_status: "unknown".into(),
            runner_version: Value::Null,
            target_version: Value::Null,
            id: "legacy".into(),
            started_at: index["started_at"]
                .as_str()
                .unwrap_or("Legacy screenshots")
                .into(),
            status: if index["status"] == "completed" {
                "completed"
            } else {
                "unknown"
            }
            .into(),
            events,
        });
    }
    let path = run_directory(project, id)?.join("run.json");
    let canonical = path.canonicalize()?;
    anyhow::ensure!(
        canonical.parent() == path.parent(),
        "replay manifest escaped its run"
    );
    let mut snapshot: ReplayRunSnapshot = serde_json::from_slice(&fs::read(canonical)?)?;
    anyhow::ensure!(snapshot.id == id, "replay identity mismatch");
    // OS file locks disappear on process death. PID-only checks would confuse
    // reused PIDs with the writer and leave interrupted runs active forever.
    if snapshot.status == "running" && history_root(project, id) == root(project) {
        let lock_path = path.with_file_name("owner.lock");
        if lock_path.exists() {
            let owner = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(lock_path)?;
            if owner.try_lock().is_ok() {
                snapshot = serde_json::from_slice(&fs::read(&path)?)?;
                if snapshot.status != "running" {
                    snapshot.events.retain(public_event);
                    return Ok(snapshot);
                }
                read_tail(&path, &mut snapshot)?;
                snapshot.events.retain(public_event);
                let missing = timestamped_missing_captures(&snapshot.events);
                snapshot.events.extend(missing);
                snapshot.evidence = teshi_core::replay_evidence::summarize(&snapshot.events, None);
                snapshot.evidence_status = snapshot.evidence.status().into();
                snapshot.status = "interrupted".into();
                snapshot.test_status = "interrupted".into();
                snapshot.acceptance_status = "interrupted".into();
                snapshot.events.push(
                    json!({"type":"end_run","status":"interrupted", "reason":"writer_exited"}),
                );
                write_atomic(&path, &snapshot)?;
                let _ = fs::remove_file(path.with_file_name("events.ndjson"));
                let _ = write_atomic(
                    &path.with_file_name("summary.json"),
                    &summarize_run_snapshot(&snapshot),
                );
                let index_path = path.with_file_name("index.json");
                if let Ok(bytes) = fs::read(&index_path) {
                    if let Ok(mut index) = serde_json::from_slice::<Value>(&bytes) {
                        index["status"] = json!("interrupted");
                        index["completed_at"] = json!(chrono::Utc::now().to_rfc3339());
                        write_atomic(&index_path, &index)?;
                    }
                }
            } else {
                read_tail(&path, &mut snapshot)?;
            }
        }
    }
    if snapshot.schema_version >= 2 {
        for event in &mut snapshot.events {
            if event["type"] == "step_screenshot" && event["capture_status"] == "available" {
                let directory = path.parent().context("missing run directory")?;
                let valid = validate_capture_files(directory, event).is_ok();
                if !valid {
                    event["capture_status"] = json!("failed");
                    event["message"] = json!("saved_screenshot_missing_or_invalid");
                }
            }
        }
        let mut tracker = EvidenceTracker::default();
        for event in &snapshot.events {
            tracker.record(event);
        }
        snapshot.evidence = tracker.summary().clone();
        snapshot.acceptance_status = snapshot.evidence.acceptance(&snapshot.test_status).into();
        snapshot.status = snapshot.acceptance_status.clone();
        snapshot.evidence_status = snapshot.evidence.status().into();
        for event in &mut snapshot.events {
            if !matches!(
                event["type"].as_str(),
                Some("case_passed" | "case_failed" | "end_example")
            ) {
                continue;
            }
            let case = event["case_id"].as_str().unwrap_or_default();
            let counts = if event["type"] == "end_example" {
                tracker.case_summary(&format!("{case}:example-{}", event["example_line"]))
            } else {
                tracker.case_summary(case)
            };
            let test = if event["type"] == "case_passed" || event["status"] == "passed" {
                "passed"
            } else {
                "failed"
            };
            event["evidence"] = json!(counts);
            event["evidence_status"] = json!(counts.status());
            event["acceptance_status"] = json!(counts.acceptance(test));
        }
    }
    // Never forward malformed or unmarked external evidence from an edited
    // manifest to a desktop or web client.
    snapshot.events.retain(public_event);
    if snapshot.schema_version < 2 {
        // Historical captures do not define the expected step plan. They can be
        // inspected, but cannot prove completeness under the current policy.
        snapshot.test_status = snapshot.status.clone();
        snapshot.evidence = teshi_core::replay_evidence::summarize(&snapshot.events, None);
        snapshot.evidence_status = "unknown".into();
        snapshot.acceptance_status = if snapshot.test_status == "passed" {
            "unverified".into()
        } else {
            snapshot.test_status.clone()
        };
        snapshot.status = snapshot.acceptance_status.clone();
    }
    Ok(snapshot)
}

/// List run summaries, newest first, without loading image bytes into the UI.
///
/// # Errors
/// Returns an error when the project history directory cannot be enumerated.
pub fn list_replay_runs(project: &Path) -> Result<Vec<ReplayRunSnapshot>> {
    let mut runs = Vec::new();
    if let Ok(mut legacy) = load_replay_run(project, "legacy") {
        legacy.events.clear();
        runs.push(legacy);
    }
    for entry in history_entries(project) {
        if let Some(id) = entry.file_name().to_str() {
            if let Ok(mut run) = load_replay_run(project, id) {
                run.events.clear();
                runs.push(run);
            }
        }
    }
    runs.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    Ok(runs)
}

/// Load only an image explicitly associated with a step in this run.
///
/// # Errors
/// Returns an error for missing, oversized, unassociated, or escaped images.
pub fn load_replay_image(project: &Path, id: &str, filename: &str) -> Result<Vec<u8>> {
    anyhow::ensure!(
        Path::new(filename)
            .file_name()
            .and_then(|name| name.to_str())
            == Some(filename),
        "invalid screenshot name"
    );
    let run = load_replay_run(project, id)?;
    anyhow::ensure!(run.events.iter().any(|event| event["type"] == "step_screenshot" && event["screenshot_file"] == filename), "screenshot does not belong to this run");
    let directory = run_directory(project, id)?;
    let path = directory
        .join(filename)
        .canonicalize()
        .context("saved screenshot is missing")?;
    anyhow::ensure!(
        path.parent() == Some(directory.as_path()),
        "screenshot escaped its run"
    );
    anyhow::ensure!(
        fs::metadata(&path)?.len() <= 16 * 1024 * 1024,
        "screenshot is too large"
    );
    let bytes = fs::read(path)?;
    validate_replay_image(&bytes)?;
    Ok(bytes)
}

fn validate_capture_files(directory: &Path, event: &Value) -> Result<(u32, u32, &'static str)> {
    let read = |key: &str| -> Result<Vec<u8>> {
        let filename = event[key]
            .as_str()
            .context("capture artifact name missing")?;
        anyhow::ensure!(
            Path::new(filename).file_name().and_then(|v| v.to_str()) == Some(filename),
            "invalid capture artifact name"
        );
        let path = directory
            .join(filename)
            .canonicalize()
            .context("saved capture artifact missing")?;
        anyhow::ensure!(
            path.parent() == Some(directory),
            "capture artifact escaped its run"
        );
        anyhow::ensure!(
            fs::metadata(&path)?.len() <= 16 * 1024 * 1024,
            "capture artifact too large"
        );
        Ok(fs::read(path)?)
    };
    let bytes = read("screenshot_file")?;
    validate_replay_image(&bytes)?;
    if event["source"] == "pty" {
        anyhow::ensure!(!read("svg_file")?.is_empty(), "terminal SVG missing");
        read("text_file")?;
    }
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else {
        "jpeg"
    };
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()?
        .into_dimensions()?;
    Ok((width, height, format))
}

/// Record target executable content identity without substituting runner identity.
/// An unresolved target retains an explicit reason instead of an invented version.
pub fn target_executable_identity(program: &Path) -> Value {
    use sha2::{Digest, Sha256};
    let identity = (|| -> std::io::Result<String> {
        use std::io::Read;
        let mut file = fs::File::open(program)?;
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hash.update(&buffer[..read]);
        }
        Ok(format!("{:x}", hash.finalize()))
    })();
    match identity {
        Ok(hash) => json!({"type":"target_identity","program":program,"sha256":hash}),
        Err(error) => {
            json!({"type":"target_identity","program":program,"status":"unknown","reason":error.to_string()})
        }
    }
}

/// Validate image format, dimensions and bounded decoding before publishing.
///
/// # Errors
/// Returns decoding, size or unsupported-format errors.
pub fn validate_replay_image(bytes: &[u8]) -> Result<()> {
    anyhow::ensure!(
        !bytes.is_empty() && bytes.len() <= 16 * 1024 * 1024,
        "invalid screenshot size"
    );
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    anyhow::ensure!(
        matches!(
            reader.format(),
            Some(image::ImageFormat::Jpeg | image::ImageFormat::Png)
        ),
        "unsupported screenshot format"
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().context("saved screenshot is unreadable")?;
    Ok(())
}

fn write_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut temporary =
        tempfile::NamedTempFile::new_in(path.parent().context("manifest has no parent")?)?;
    {
        let mut writer = BufWriter::new(&mut temporary);
        serde_json::to_writer_pretty(&mut writer, value)?;
        writer.flush()?;
    }
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_relative_splits_slash_segments() {
        let joined = join_relative(Path::new("project"), LEGACY_ROOT);
        let tail: Vec<_> = joined
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            tail,
            vec!["project", ".teshi", "logs", "replay-screenshots"]
        );
        #[cfg(windows)]
        assert_eq!(
            join_relative(Path::new(r"\\?\C:\project"), LEGACY_ROOT),
            Path::new(r"\\?\C:\project\.teshi\logs\replay-screenshots")
        );
    }

    #[test]
    fn mixed_history_reads_old_runs_without_repair_and_prefers_current() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let old = ReplayEvidenceRun::create(root).unwrap().id().to_string();
        let legacy = root.join(LEGACY_ROOT).join(&old);
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::rename(root.join(RUN_ROOT).join(&old), &legacy).unwrap();
        let manifest = legacy.join("run.json");
        let bytes = fs::read(&manifest).unwrap();
        let current = ReplayEvidenceRun::create(root).unwrap();
        assert_eq!(list_replay_runs(root).unwrap().len(), 2);
        assert_eq!(fs::read(&manifest).unwrap(), bytes);
        fs::create_dir_all(root.join(RUN_ROOT).join(&old)).unwrap();
        assert_eq!(history_root(root, &old), root.join(RUN_ROOT));
        assert_eq!(history_entries(root).count(), 2);
        assert!(current
            .directory()
            .ends_with(Path::new(RUN_ROOT).join(current.id())));
    }

    #[test]
    fn file_sections_reject_escapes_and_oversized_content() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let mut run = ReplayEvidenceRun::create(root).unwrap();
        let dir = run.directory().join("payloads");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("one"), "safe").unwrap();
        assert_eq!(
            read_section(root, run.id(), "payloads/one").unwrap(),
            "safe"
        );
        assert!(read_section(root, run.id(), "payloads/../run.json").is_err());
        assert!(read_section(root, "legacy", "payloads/one").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(run.directory().join("run.json"), dir.join("link")).unwrap();
            assert!(read_section(root, run.id(), "payloads/link").is_err());
        }
        fs::File::create(dir.join("big"))
            .unwrap()
            .set_len(8 * 1024 * 1024 + 1)
            .unwrap();
        assert!(read_section(root, run.id(), "payloads/big").is_err());
        assert!(run
            .record(json!({"type":"evidence","redacted":false,"title":"private"}))
            .is_err());
        assert!(!fs::read_to_string(run.directory().join("run.json"))
            .unwrap()
            .contains("private"));
    }

    #[test]
    fn capture_failure_blocks_acceptance_without_changing_tests_or_losing_following_steps() {
        let project = tempfile::tempdir().unwrap();
        let mut run = ReplayEvidenceRun::create(project.path()).unwrap();
        for line in 1..=3 {
            run.record(json!({"type":"planned_step","case_id":"row1","step_id":format!("L{line}"),"feature":"a.feature"})).unwrap();
        }
        run.record(json!({"type":"step_screenshot","case_id":"row1","step_id":"L1","capture_status":"failed","message":"executor_busy"})).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let image = run
            .screenshot(
                &png.into_inner(),
                json!({"case_id":"row1","step_id":"L2","status":"passed"}),
            )
            .unwrap();
        run.record(json!({"type":"end_run","failed":0})).unwrap();
        assert_eq!(run.snapshot().test_status, "passed");
        assert_eq!(run.snapshot().acceptance_status, "incomplete");
        assert_eq!(
            (
                run.snapshot().evidence.required,
                run.snapshot().evidence.saved,
                run.snapshot().evidence.failed,
                run.snapshot().evidence.not_executed
            ),
            (3, 1, 1, 1)
        );
        assert!(run.ensure_accepted().is_err());
        let restored = load_replay_run(project.path(), run.id()).unwrap();
        assert_eq!(restored.events[3]["message"], "executor_busy");
        fs::remove_file(
            run.directory()
                .join(image["screenshot_file"].as_str().unwrap()),
        )
        .unwrap();
        let restored = load_replay_run(project.path(), run.id()).unwrap();
        assert_eq!(restored.evidence.saved, 0);
        assert_eq!(restored.evidence.failed, 2);
    }

    #[test]
    fn nonvisual_output_is_explicitly_exempt_and_unrecorded_capture_is_missing() {
        let project = tempfile::tempdir().unwrap();
        let mut run = ReplayEvidenceRun::create(project.path()).unwrap();
        run.record(json!({"type":"step_screenshot","step_id":"cli","capture_status":"not_applicable","source":"cli","message":"no viewport","stdout":"ok","stderr":"","exit_code":0})).unwrap();
        run.record(json!({"type":"end_run","failed":0})).unwrap();
        assert!(run.ensure_accepted().is_ok());
        assert_eq!(run.snapshot().evidence.not_applicable, 1);
        let mut other = ReplayEvidenceRun::create(project.path()).unwrap();
        other
            .record(json!({"type":"start_step","step_id":"ui"}))
            .unwrap();
        other.record(json!({"type":"end_run","failed":0})).unwrap();
        assert_eq!(other.snapshot().evidence.missing, 1);
        assert_eq!(other.snapshot().status, "incomplete");
    }

    #[test]
    fn old_run_without_an_expected_plan_is_unverified_and_is_not_rewritten() {
        let project = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let directory = root(project.path()).join(&id);
        fs::create_dir_all(&directory).unwrap();
        let original =
            json!({"id":id,"started_at":"2026-10-20","status":"passed","events":[]}).to_string();
        fs::write(directory.join("run.json"), &original).unwrap();
        let snapshot = load_replay_run(project.path(), &id).unwrap();
        assert_eq!(snapshot.test_status, "passed");
        assert_eq!(snapshot.acceptance_status, "unverified");
        assert_eq!(snapshot.evidence_status, "unknown");
        assert_eq!(
            fs::read_to_string(directory.join("run.json")).unwrap(),
            original
        );
    }

    #[test]
    fn an_unacceptable_frame_is_retained_without_becoming_accepted() {
        let project = tempfile::tempdir().unwrap();
        let mut run = ReplayEvidenceRun::create(project.path()).unwrap();
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let image=run.screenshot(&bytes.into_inner(),json!({"step_id":"closing","capture_status":"failed","message":"engine_did_not_confirm_capture_before_close"})).unwrap();
        run.record(json!({"type":"end_run","failed":0})).unwrap();
        assert_eq!(run.snapshot().status, "incomplete");
        assert_eq!(run.snapshot().evidence.failed, 1);
        assert!(!load_replay_image(
            project.path(),
            run.id(),
            image["screenshot_file"].as_str().unwrap()
        )
        .unwrap()
        .is_empty());
    }

    #[test]
    fn legacy_index_is_read_without_rewriting_or_inventing_step_results() {
        let project = tempfile::tempdir().unwrap();
        fs::create_dir_all(project.path().join(LEGACY_ROOT)).unwrap();
        let index = json!({"feature":"old.feature", "status":"completed", "started_at":"123.5",
            "steps":[{"step_line":8,"step_keyword":"Then","step_text":"image exists","screenshot_file":"old.jpg","captured_at":"123.6"}]});
        let raw = index.to_string();
        fs::write(project.path().join(LEGACY_ROOT).join("index.json"), &raw).unwrap();
        let run = load_replay_run(project.path(), "legacy").unwrap();
        assert_eq!(run.events[1]["status"], "unknown");
        assert_eq!(run.events[1]["screenshot_file"], "old.jpg");
        assert_eq!(list_replay_runs(project.path()).unwrap()[0].id, "legacy");
        assert_eq!(
            fs::read_to_string(project.path().join(LEGACY_ROOT).join("index.json")).unwrap(),
            raw
        );
        assert!(!project.path().join(LEGACY_ROOT).join("run.json").exists());
    }

    #[test]
    fn captures_are_available_before_completion_and_survive_failure_and_reopen() {
        let project = tempfile::tempdir().unwrap();
        let mut run = ReplayEvidenceRun::create(project.path()).unwrap();
        let id = run.id().to_string();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        let image = run
            .screenshot(&bytes, json!({"step_id":"one", "status":"failed"}))
            .unwrap();
        assert_eq!(
            load_replay_run(project.path(), &id).unwrap().status,
            "running"
        );
        assert_eq!(
            load_replay_image(
                project.path(),
                &id,
                image["screenshot_file"].as_str().unwrap()
            )
            .unwrap(),
            bytes
        );
        run.record(json!({"type":"end_run", "failed":1})).unwrap();
        drop(run);
        assert_eq!(
            load_replay_run(project.path(), &id).unwrap().status,
            "failed"
        );
        let second = ReplayEvidenceRun::create(project.path()).unwrap();
        assert_ne!(second.id(), id);
        assert_eq!(list_replay_runs(project.path()).unwrap().len(), 2);
        assert!(load_replay_image(
            project.path(),
            second.id(),
            image["screenshot_file"].as_str().unwrap()
        )
        .is_err());
        let other = tempfile::tempdir().unwrap();
        assert!(load_replay_run(other.path(), &id).is_err());
        assert!(load_replay_run(project.path(), "../run").is_err());
        assert!(load_replay_image(project.path(), &id, "../image.jpg").is_err());
        let image_path = run_directory(project.path(), &id)
            .unwrap()
            .join(image["screenshot_file"].as_str().unwrap());
        fs::write(&image_path, b"\xff\xd8corrupt").unwrap();
        assert!(load_replay_image(
            project.path(),
            &id,
            image["screenshot_file"].as_str().unwrap()
        )
        .is_err());
        fs::remove_file(
            run_directory(project.path(), &id)
                .unwrap()
                .join(image["screenshot_file"].as_str().unwrap()),
        )
        .unwrap();
        assert!(load_replay_image(
            project.path(),
            &id,
            image["screenshot_file"].as_str().unwrap()
        )
        .is_err());
    }

    #[test]
    fn failed_append_keeps_the_tail_until_a_full_checkpoint_succeeds() {
        let project = tempfile::tempdir().unwrap();
        let mut run = ReplayEvidenceRun::create_streaming(project.path()).unwrap();
        let journal = run.directory().join("events.ndjson");
        let manifest = run.directory().join("run.json");
        run.record(json!({"type":"start_run"})).unwrap();

        // Simulate a torn write followed by a write error on the same journal.
        let mut lines = fs::read(&journal).unwrap();
        lines.extend_from_slice(b"{\"type\":");
        fs::write(&journal, &lines).unwrap();
        run.journal = Journal::Streaming(fs::File::open(&journal).unwrap());
        // Block the fallback checkpoint too. Recovery still needs the valid prefix.
        let previous = run.directory().join("previous.json");
        fs::rename(&manifest, &previous).unwrap();
        fs::create_dir(&manifest).unwrap();
        assert!(run
            .record(json!({"type":"start_case","case_id":"a"}))
            .is_err());
        assert_eq!(fs::read(&journal).unwrap(), lines);
        fs::remove_dir(&manifest).unwrap();
        fs::rename(previous, &manifest).unwrap();
        let live = load_replay_run(project.path(), run.id()).unwrap();
        assert_eq!(live.events, vec![json!({"type":"start_run"})]);

        run.record(json!({"type":"case_passed","case_id":"a"}))
            .unwrap();
        assert!(!journal.exists());
        run.record(json!({"type":"start_case","case_id":"b"}))
            .unwrap();
        let live = load_replay_run(project.path(), run.id()).unwrap();
        assert_eq!(live.events, run.snapshot().events);
        assert_eq!(live.events.len(), 4);
        assert_eq!(live.events[1]["type"], "start_case");
    }

    #[test]
    fn streaming_tail_survives_crash_and_ignores_partial_last_line() {
        let project = tempfile::tempdir().unwrap();
        let mut run = ReplayEvidenceRun::create_streaming(project.path()).unwrap();
        run.record(json!({"type":"planned_step","case_id":"a","step_id":"s"}))
            .unwrap();
        run.checkpoint().unwrap();
        let path = run.directory().join("run.json");
        let prefix = fs::read(&path).unwrap();
        run.record(json!({"type":"start_step","case_id":"a","step_id":"s"}))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), prefix);
        let live = load_replay_run(project.path(), run.id()).unwrap();
        assert_eq!(live.events, run.snapshot().events);
        assert_eq!(live.evidence.missing, 1);
        let id = run.id().to_owned();
        let journal = run.directory().join("events.ndjson");
        let mut lines = fs::read(&journal).unwrap();
        lines.extend_from_slice(b"{\"type\":");
        drop(run);
        fs::write(path, prefix).unwrap();
        fs::write(journal, lines).unwrap();
        for _ in 0..2 {
            let recovered = load_replay_run(project.path(), &id).unwrap();
            assert_eq!(recovered.status, "interrupted");
            assert_eq!(recovered.events.len(), 4);
            assert_eq!(recovered.events[2]["capture_status"], "missing");
            let timestamp = recovered.events[2]["recorded_at"].as_str().unwrap();
            assert!(chrono::DateTime::parse_from_rfc3339(timestamp).is_ok());
            assert_eq!(recovered.events[3]["reason"], "writer_exited");
        }
    }

    #[test]
    fn interleaved_cases_keep_independent_coverage_across_checkpoints() {
        let project = tempfile::tempdir().unwrap();
        let mut run = ReplayEvidenceRun::create_streaming(project.path()).unwrap();
        for case in ["a", "b"] {
            run.record(json!({"type":"planned_step","case_id":case,"step_id":"s","screenshot_required":case=="a"})).unwrap();
        }
        run.checkpoint().unwrap();
        for case in ["b", "a"] {
            run.record(json!({"type":"step_screenshot","case_id":case,"step_id":"s","capture_status":"not_applicable"})).unwrap();
            run.record(json!({"type":"case_passed","case_id":case}))
                .unwrap();
        }
        run.record(json!({"type":"end_run","passed":2})).unwrap();
        let live = run.snapshot();
        assert_eq!(live.events[3]["acceptance_status"], "passed");
        assert_eq!(live.events[5]["acceptance_status"], "incomplete");
        assert_eq!(live.evidence.failed, 1);
        assert_eq!(live.evidence.not_applicable, 1);
        let path = run.directory().join("run.json");
        let saved: ReplayRunSnapshot = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved.events, live.events);
        assert_eq!(saved.evidence, live.evidence);
        let directory = run.directory().to_owned();
        drop(run);
        assert!(!directory.join("events.ndjson").exists());
    }

    #[test]
    fn abandoned_writer_is_interrupted_but_live_writer_is_not() {
        let project = tempfile::tempdir().unwrap();
        let mut run = ReplayEvidenceRun::create(project.path()).unwrap();
        run.record(json!({"type":"step_result", "status":"passed"}))
            .unwrap();
        let id = run.id().to_owned();
        let path = run.directory().join("run.json");
        let live = fs::read(&path).unwrap();
        assert_eq!(
            load_replay_run(project.path(), &id).unwrap().status,
            "running"
        );
        drop(run);
        // Reproduce the durable state left by abrupt process death: a running
        // manifest and an unlocked owner file, with its last result intact.
        fs::write(&path, live).unwrap();
        let recovered = load_replay_run(project.path(), &id).unwrap();
        assert_eq!(recovered.status, "interrupted");
        assert_eq!(recovered.events[0]["status"], "passed");
        let persisted: ReplayRunSnapshot =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(persisted.status, "interrupted");
        let summary: ReplayRunSummary = serde_json::from_slice(
            &fs::read(
                run_directory(project.path(), &id)
                    .unwrap()
                    .join("summary.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(summary.status, "interrupted");
        assert_eq!(summary.id, id);
    }
}
