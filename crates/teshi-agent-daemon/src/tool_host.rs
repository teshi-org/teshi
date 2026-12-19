//! Headless daemon-side host tool execution for ACP (`teshi-authoring`) and Native agents.
//!
//! Executes non-UI tools directly against disk, the requirement store, the browser broker,
//! and the routed test runner so background conversations keep progressing with zero
//! attached TUI clients. Feature-file edits return a [`PendingFileChangeView`] diff that
//! the daemon either applies immediately (`Auto` / `Bypass`) or parks for multi-client
//! manual approval (`Manual`). Pure MindMap view tools return a [`UiHint`] broadcast to
//! attached clients and succeed silently when detached.

use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use teshi_agent::pipeline::{
    GenerationPlan, GenerationStage, Requirement, RequirementSourceRef, RequirementSourceScope,
    ReviewPolicy, documents_in_scope, read_document_in_scope, revalidate_source_refs,
    validate_plan_test_point_ids_with_policy, validate_test_point_links_in_scope,
};
use teshi_core::authoring::{
    AuthoringArtifacts, HierarchyPath, RequirementIterationFilter, RequirementLink,
    RequirementProjectFilter, RequirementStoreId, ReviewState, TestPoint, merge_scenario_tags,
};
use teshi_core::gherkin::{BddFeature, ScenarioKind, discover_feature_paths, parse_feature};
use teshi_core::gherkin_lang::{GherkinLanguages, StructuralType};
use teshi_core::llm::ToolCall;
use teshi_engine::{
    BrowserAction, BrowserElementInput, BrowserOperation, BrowserOperations, BrowserTarget,
    load_authoring_artifacts, save_test_points,
};

use crate::protocol::{PendingFileChangeView, UiHint};

/// Per-session headless authoring pipeline state tracked inside the daemon.
#[derive(Debug, Default, Clone)]
pub struct HeadlessGenerationState {
    /// Current authoring generation stage.
    pub stage: GenerationStage,
    /// Most recently submitted requirement bundle.
    pub requirement: Option<Requirement>,
    /// Most recently accepted generation plan.
    pub plan: Option<GenerationPlan>,
    /// Active review policy (`Strict` by default).
    pub review_policy: ReviewPolicy,
    /// Resolved requirement source scope for this session.
    pub scope: Option<RequirementSourceScope>,
}

/// Outcome of executing one host tool headlessly inside the daemon.
#[derive(Debug)]
pub struct HeadlessToolOutcome {
    /// Text result (`Ok(output)` or `Err(error_message)`) returned to the agent.
    pub result: Result<String, String>,
    /// Proposed file mutation awaiting manual approval (or immediate apply under Auto/Bypass).
    pub proposed_file_change: Option<PendingFileChangeView>,
    /// Pure UI view hint to broadcast to attached clients.
    pub ui_hint: Option<UiHint>,
    /// Absolute disk paths modified directly by this tool (e.g. `testpoints.json`).
    pub modified_files: Vec<PathBuf>,
    /// Optional visual observation note appended for Native LLM continuations.
    pub observation_message: Option<String>,
    /// Captured browser screenshot attached to the next Native LLM request.
    pub visual_observation: Option<teshi_engine::BrowserScreenshot>,
}

impl HeadlessToolOutcome {
    fn ok(text: String) -> Self {
        Self {
            result: Ok(text),
            proposed_file_change: None,
            ui_hint: None,
            modified_files: Vec::new(),
            observation_message: None,
            visual_observation: None,
        }
    }

    fn err(message: impl Into<String>) -> Self {
        Self {
            result: Err(message.into()),
            proposed_file_change: None,
            ui_hint: None,
            modified_files: Vec::new(),
            observation_message: None,
            visual_observation: None,
        }
    }
}

/// Returns `true` for every Teshi host tool implemented by the headless daemon [`execute_tool`].
pub fn is_supported_headless_tool(name: &str) -> bool {
    matches!(
        name,
        "highlight_mindmap_nodes"
            | "apply_mindmap_filter"
            | "get_workspace_info"
            | "get_project_info"
            | "get_feature_content"
            | "search_features"
            | "validate_feature"
            | "list_requirement_documents"
            | "read_requirement_document"
            | "submit_requirements"
            | "propose_test_points"
            | "generate_plan"
            | "create_feature_file"
            | "insert_scenario"
            | "update_step"
            | "delete_scenario"
            | "rename_scenario"
            | "reorder_steps"
            | "run_tests"
            | "observe_page"
            | "browser_snapshot"
            | "browser_click"
            | "browser_type"
            | "browser_assert"
            | "browser_go_back"
    )
}

/// Returns `true` for headless tools that perform blocking subprocess or network I/O
/// and must execute off the `SessionManager` lock.
pub fn is_blocking_headless_tool(name: &str) -> bool {
    matches!(
        name,
        "run_tests"
            | "observe_page"
            | "browser_snapshot"
            | "browser_click"
            | "browser_type"
            | "browser_assert"
            | "browser_go_back"
    )
}

/// Execute one Teshi host tool headlessly inside the daemon.
pub fn execute_tool(
    project_root: &Path,
    agent_dir: &Path,
    call: &ToolCall,
    generation: &mut HeadlessGenerationState,
) -> HeadlessToolOutcome {
    let outcome = match call.name.as_str() {
        "highlight_mindmap_nodes" => execute_highlight_mindmap_nodes(&call.arguments),
        "apply_mindmap_filter" => execute_apply_mindmap_filter(&call.arguments),
        "get_workspace_info" => {
            execute_get_workspace_info(project_root, agent_dir).map(HeadlessToolOutcome::ok)
        }
        "get_project_info" => execute_get_project_info(project_root).map(HeadlessToolOutcome::ok),
        "get_feature_content" => {
            execute_get_feature_content(project_root, &call.arguments).map(HeadlessToolOutcome::ok)
        }
        "search_features" => {
            execute_search_features(project_root, &call.arguments).map(HeadlessToolOutcome::ok)
        }
        "validate_feature" => execute_validate_feature(project_root, &call.arguments, generation)
            .map(HeadlessToolOutcome::ok),
        "list_requirement_documents" => {
            execute_list_requirement_documents(project_root, generation)
                .map(HeadlessToolOutcome::ok)
        }
        "read_requirement_document" => {
            execute_read_requirement_document(project_root, &call.arguments, generation)
                .map(HeadlessToolOutcome::ok)
        }
        "submit_requirements" => {
            execute_submit_requirements(project_root, &call.arguments, generation)
                .map(HeadlessToolOutcome::ok)
        }
        "propose_test_points" => {
            execute_propose_test_points(project_root, &call.arguments, generation)
        }
        "generate_plan" => execute_generate_plan(project_root, &call.arguments, generation)
            .map(HeadlessToolOutcome::ok),
        "create_feature_file" => {
            execute_create_feature_file(project_root, &call.arguments, &call.id)
        }
        "insert_scenario" => execute_insert_scenario(project_root, &call.arguments, &call.id),
        "update_step" => execute_update_step(project_root, &call.arguments, &call.id),
        "delete_scenario" => execute_delete_scenario(project_root, &call.arguments, &call.id),
        "rename_scenario" => execute_rename_scenario(project_root, &call.arguments, &call.id),
        "reorder_steps" => execute_reorder_steps(project_root, &call.arguments, &call.id),
        "run_tests" => {
            execute_run_tests(project_root, &call.arguments).map(HeadlessToolOutcome::ok)
        }
        "observe_page" => execute_observe_page(project_root),
        "browser_snapshot" => execute_browser_snapshot(project_root).map(HeadlessToolOutcome::ok),
        "browser_click" => {
            execute_browser_click(project_root, &call.arguments).map(HeadlessToolOutcome::ok)
        }
        "browser_type" => {
            execute_browser_type(project_root, &call.arguments).map(HeadlessToolOutcome::ok)
        }
        "browser_assert" => {
            execute_browser_assert(project_root, &call.arguments).map(HeadlessToolOutcome::ok)
        }
        "browser_go_back" => execute_browser_go_back(project_root).map(HeadlessToolOutcome::ok),
        other => Err(anyhow!("unknown headless tool: {other}")),
    };
    match outcome {
        Ok(res) => res,
        Err(err) => HeadlessToolOutcome::err(err.to_string()),
    }
}

/// Atomically apply an approved [`PendingFileChangeView`] to disk.
///
/// Re-validates path containment inside `change.project_root` before writing.
/// New files are created exclusively; edits are applied only while the file
/// still matches `change.old_content`.
///
/// # Errors
/// Returns validation, directory-creation, or atomic write errors, and refuses
/// stale proposals: a new file that already exists, or an edit whose target
/// no longer matches the content it was computed from.
pub fn apply_file_change_to_disk(change: &PendingFileChangeView) -> Result<()> {
    let target = validate_relative_feature_path(&change.project_root, &change.file_path)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory {}", parent.display()))?;
    }
    // Manual approvals can stay parked for hours, so the proposal may be stale:
    // never clobber a file created meanwhile or edits made after `old_content`
    // was captured.
    if change.is_new_file {
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .with_context(|| {
                format!(
                    "refusing to create {}: file already exists or cannot be created",
                    change.file_path
                )
            })?;
        file.write_all(change.new_content.as_bytes())
            .with_context(|| format!("write {}", target.display()))?;
        return Ok(());
    }
    let current = fs::read_to_string(&target)
        .with_context(|| format!("read current content of {}", change.file_path))?;
    if current != change.old_content {
        bail!(
            "{} changed on disk after this change was proposed; re-run the tool against the latest content",
            change.file_path
        );
    }
    let tmp_name = format!(
        ".{}.teshi-tmp-{}",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("feature"),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = target.with_file_name(tmp_name);
    fs::write(&tmp_path, change.new_content.as_bytes())
        .with_context(|| format!("write temporary file {}", tmp_path.display()))?;
    fs::rename(&tmp_path, &target).or_else(|_| {
        // Fallback when rename across devices or Windows overwrite fails.
        let write_res = fs::write(&target, change.new_content.as_bytes());
        let _ = fs::remove_file(&tmp_path);
        write_res
    })?;
    Ok(())
}

// ── Path & feature resolution helpers ────────────────────────────────────────

/// Validate that `raw` names a `.feature` file inside `project_root`.
///
/// Mirrors the TUI host-tool contract: only relative `.feature` paths with a
/// non-empty stem are accepted, so headless mutation tools (which may run under
/// Auto/Bypass approval) can never create or overwrite other file types.
fn validate_relative_feature_path(project_root: &Path, raw: &str) -> Result<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        bail!("feature file path cannot be empty or contain NUL characters");
    }
    if !trimmed.ends_with(".feature") {
        bail!("feature file path must end with '.feature', got: {trimmed}");
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        bail!("feature path must be relative to the project root: {trimmed}");
    }
    for component in rel.components() {
        if matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            bail!("feature path cannot traverse outside the project root: {trimmed}");
        }
    }
    let stem = rel
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".feature"))
        .unwrap_or("");
    if stem.trim().is_empty() {
        bail!("feature file path must have a non-empty name before '.feature', got: {trimmed}");
    }
    let full = project_root.join(rel);
    // Without a canonical root the symlink containment checks below cannot run,
    // so refuse instead of silently skipping them.
    let canon_root = fs::canonicalize(project_root).with_context(|| {
        format!(
            "project root is not accessible for feature path {trimmed}: {}",
            project_root.display()
        )
    })?;
    if let Ok(canon_full) = fs::canonicalize(&full) {
        if !canon_full.starts_with(&canon_root) {
            bail!("feature path resolves outside the project root: {trimmed}");
        }
    } else {
        // For non-existent targets (e.g. `create_feature_file`), canonicalize the nearest
        // existing ancestor so symlinks inside `project_root` cannot escape it.
        let mut ancestor = full.parent();
        while let Some(dir) = ancestor {
            if dir.exists() || fs::symlink_metadata(dir).is_ok() {
                let canon_dir = fs::canonicalize(dir)
                    .with_context(|| format!("canonicalize parent directory for {trimmed}"))?;
                if !canon_dir.starts_with(&canon_root) {
                    bail!("feature path resolves outside the project root: {trimmed}");
                }
                break;
            }
            ancestor = dir.parent();
        }
    }
    Ok(full)
}

fn discover_project_features(project_root: &Path) -> Result<Vec<(PathBuf, BddFeature)>> {
    let paths = discover_feature_paths(project_root, true)?;
    let mut features = Vec::new();
    for path in paths {
        if let Ok(content) = fs::read_to_string(&path) {
            let rel = path
                .strip_prefix(project_root)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| path.clone());
            let parsed = parse_feature(&content, rel);
            features.push((path, parsed));
        }
    }
    Ok(features)
}

fn resolve_existing_feature(
    project_root: &Path,
    file_path: &str,
) -> Result<(PathBuf, String, BddFeature)> {
    let normalized = teshi_engine::path_util::logical_key(file_path.trim());
    let candidate = if Path::new(file_path).is_absolute() {
        let abs = PathBuf::from(file_path);
        if let (Ok(canon_root), Ok(canon_abs)) =
            (fs::canonicalize(project_root), fs::canonicalize(&abs))
            && canon_abs.starts_with(&canon_root)
        {
            abs
        } else {
            bail!("feature path is outside the project root: {file_path}");
        }
    } else {
        let direct = validate_relative_feature_path(project_root, file_path)?;
        if direct.is_file() {
            direct
        } else {
            // Fall back to suffix match across discovered feature files (matching TUI behavior).
            let discovered = discover_feature_paths(project_root, true)?;
            discovered
                .into_iter()
                .find(|path| {
                    teshi_engine::path_util::logical_keys_match(
                        &teshi_engine::path_util::display_relative(project_root, path),
                        &normalized,
                    ) || teshi_engine::path_util::logical_key_ends_with(
                        &teshi_engine::path_util::display_relative(project_root, path),
                        &normalized,
                    )
                })
                .ok_or_else(|| anyhow!("feature file not found: {file_path}"))?
        }
    };
    let content = fs::read_to_string(&candidate)
        .with_context(|| format!("read feature file {}", candidate.display()))?;
    let rel = candidate
        .strip_prefix(project_root)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| candidate.clone());
    let feature = parse_feature(&content, rel.clone());
    let rel_str = teshi_engine::path_util::display_relative(project_root, &candidate);
    Ok((candidate, rel_str, feature))
}

fn read_feature_lines(content: &str) -> Vec<String> {
    content.lines().map(str::to_string).collect()
}

/// Exclusive 0-based end of the source block owned by `steps[idx]`.
///
/// Middle steps include everything up to the next step header so blank lines
/// and comments move with the preceding step. The last step includes its
/// docstring or data table, which live on the lines after the keyword.
fn step_block_end(steps: &[teshi_core::gherkin::BddStep], idx: usize, lines: &[String]) -> usize {
    if idx + 1 < steps.len() {
        return steps[idx + 1].line_number.saturating_sub(1);
    }
    last_step_block_end(lines, steps[idx].line_number.saturating_sub(1))
}

fn last_step_block_end(lines: &[String], start: usize) -> usize {
    let mut i = start.saturating_add(1);
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    if i >= lines.len() {
        return lines.len();
    }
    let trimmed = lines[i].trim();
    if trimmed.starts_with("\"\"\"") || trimmed.starts_with("```") {
        let marker = &trimmed[..3];
        i += 1;
        while i < lines.len() {
            if lines[i].trim().starts_with(marker) {
                return i + 1;
            }
            i += 1;
        }
        return lines.len();
    }
    if trimmed.starts_with('|') {
        while i < lines.len() && lines[i].trim().starts_with('|') {
            i += 1;
        }
        return i;
    }
    start.saturating_add(1)
}

fn join_feature_lines(lines: &[String], trailing_newline: bool) -> String {
    let mut joined = lines.join("\n");
    if trailing_newline && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// Allocate `tp-{n}` from the highest existing numeric suffix, matching the TUI.
fn next_test_point_id(existing: &[TestPoint]) -> String {
    let mut max_n = 0u64;
    for tp in existing {
        if let Some(n) = tp.id.strip_prefix("tp-").and_then(|s| s.parse().ok()) {
            max_n = max_n.max(n);
        }
    }
    format!("tp-{}", max_n + 1)
}

fn short_name(name: &str) -> String {
    if name.chars().count() > 30 {
        let prefix: String = name.chars().take(27).collect();
        format!("{prefix}...")
    } else {
        name.to_string()
    }
}

// ── UI Hint tools ────────────────────────────────────────────────────────────

fn is_valid_mindmap_color(color: &str) -> bool {
    matches!(
        color.trim().to_ascii_lowercase().as_str(),
        "red" | "green" | "yellow" | "blue" | "cyan" | "magenta" | "white" | "gray" | "grey"
    )
}

fn execute_highlight_mindmap_nodes(args_json: &str) -> Result<HeadlessToolOutcome> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let cond = args
        .get("match_condition")
        .context("missing 'match_condition'")?
        .as_object()
        .context("'match_condition' must be an object")?;
    let cond_type = cond
        .get("type")
        .and_then(Value::as_str)
        .context("missing 'match_condition.type'")?;
    if cond_type != "step_contains" {
        bail!("unknown match condition type: {cond_type}");
    }
    let cond_text = cond
        .get("text")
        .and_then(Value::as_str)
        .context("missing 'match_condition.text'")?;
    let color = args
        .get("color")
        .and_then(Value::as_str)
        .context("missing 'color'")?;
    if !is_valid_mindmap_color(color) {
        bail!("unknown color: {color}");
    }
    Ok(HeadlessToolOutcome {
        result: Ok(format!(
            "Highlighted MindMap nodes matching 'step_contains={cond_text}' in {color}"
        )),
        proposed_file_change: None,
        ui_hint: Some(UiHint::HighlightMindmapNodes {
            step_contains: cond_text.to_string(),
            color: color.to_string(),
        }),
        modified_files: Vec::new(),
        observation_message: None,
        visual_observation: None,
    })
}

fn execute_apply_mindmap_filter(args_json: &str) -> Result<HeadlessToolOutcome> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let filter_type = args
        .get("filter_type")
        .and_then(Value::as_str)
        .context("missing 'filter_type'")?;
    match filter_type {
        "clear" => Ok(HeadlessToolOutcome {
            result: Ok("Cleared MindMap filter and highlights".into()),
            proposed_file_change: None,
            ui_hint: Some(UiHint::ClearMindmapFilter),
            modified_files: Vec::new(),
            observation_message: None,
            visual_observation: None,
        }),
        "name_contains" => {
            let value = args
                .get("value")
                .and_then(Value::as_str)
                .context("missing 'value' for 'name_contains' filter")?;
            Ok(HeadlessToolOutcome {
                result: Ok(format!("Applied MindMap filter: name_contains='{value}'")),
                proposed_file_change: None,
                ui_hint: Some(UiHint::FilterMindmapByName {
                    value: value.to_string(),
                }),
                modified_files: Vec::new(),
                observation_message: None,
                visual_observation: None,
            })
        }
        other => bail!("unknown filter_type: {other}"),
    }
}

// ── Read-only project & workspace tools ──────────────────────────────────────

fn execute_get_workspace_info(project_root: &Path, agent_dir: &Path) -> Result<String> {
    let root = teshi_engine::workspace::workspaces_dir(None)?;
    let registry = teshi_engine::workspace::load_registry(&root)?;
    let Some(workspace) = teshi_engine::workspace::workspace_for_path(&registry, agent_dir) else {
        return Ok(format!(
            "{} belongs to no Teshi workspace. Use `teshi workspace new/attach` to register it.",
            agent_dir.display()
        ));
    };
    Ok(teshi_engine::workspace::format_workspace_info(
        workspace,
        agent_dir,
        project_root,
        &root,
    ))
}

fn execute_get_project_info(project_root: &Path) -> Result<String> {
    let features = discover_project_features(project_root)?;
    if features.is_empty() {
        return Ok(format!(
            "Project directory: {}\nFeature files: 0\n\nThe project is empty — there are no .feature files to inspect or edit.",
            project_root.display()
        ));
    }
    let total_scenarios: usize = features.iter().map(|(_, f)| f.scenario_count()).sum();
    let total_steps: usize = features
        .iter()
        .map(|(_, f)| {
            f.background.as_ref().map_or(0, |bg| bg.steps.len())
                + f.all_scenarios()
                    .iter()
                    .map(|s| s.steps.len())
                    .sum::<usize>()
        })
        .sum();
    let total_backgrounds: usize = features
        .iter()
        .filter(|(_, f)| f.background.is_some())
        .count();
    let file_lines: Vec<String> = features
        .iter()
        .map(|(_, f)| format!("  - {}", f.file_path.display()))
        .collect();
    Ok(format!(
        "Project directory: {}\nFeature files: {}\nTotal scenarios: {total_scenarios}\nTotal steps: {total_steps}\nFeatures with backgrounds: {total_backgrounds}\nFiles:\n{}",
        project_root.display(),
        features.len(),
        file_lines.join("\n")
    ))
}

fn execute_get_feature_content(project_root: &Path, args_json: &str) -> Result<String> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_path = args
        .get("file_path")
        .and_then(Value::as_str)
        .context("missing 'file_path'")?;
    let (_, _, feature) = resolve_existing_feature(project_root, file_path)?;
    let mut out = String::new();
    out.push_str(&format!(
        "File: {} ({} lines)\n",
        feature.file_path.display(),
        feature.line_count
    ));
    out.push_str(&format!(
        "Feature: {} ({})\n",
        feature.name, feature.language
    ));
    if !feature.tags.is_empty() {
        out.push_str(&format!("Tags: {}\n", feature.tags.join(" ")));
    }
    if !feature.description.is_empty() {
        out.push_str("Description:\n");
        for line in &feature.description {
            out.push_str(&format!("  {line}\n"));
        }
    }
    if let Some(bg) = &feature.background {
        out.push_str(&format!("\nBackground (line {}):\n", bg.line_number));
        for step in &bg.steps {
            out.push_str(&format!(
                "  [{:?}] {} {} (line {})\n",
                step.keyword_type, step.keyword, step.text, step.line_number
            ));
        }
    }
    for scenario in feature.all_scenarios() {
        let kind_label = match scenario.kind {
            ScenarioKind::Scenario => "Scenario",
            ScenarioKind::ScenarioOutline => "Scenario Outline",
        };
        out.push_str(&format!(
            "\n{kind_label}: {} (line {})\n",
            scenario.name, scenario.line_number
        ));
        if !scenario.tags.is_empty() {
            out.push_str(&format!("  Tags: {}\n", scenario.tags.join(" ")));
        }
        for (idx, step) in scenario.steps.iter().enumerate() {
            out.push_str(&format!(
                "  [{idx}] {} {} (line {})\n",
                step.keyword, step.text, step.line_number
            ));
        }
    }
    Ok(out)
}

fn execute_search_features(project_root: &Path, args_json: &str) -> Result<String> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let tag_filter = args.get("tag").and_then(Value::as_str);
    let step_contains = args.get("step_contains").and_then(Value::as_str);
    let name_contains = args.get("scenario_name_contains").and_then(Value::as_str);
    if tag_filter.is_none() && step_contains.is_none() && name_contains.is_none() {
        bail!(
            "at least one filter (tag, step_contains, or scenario_name_contains) must be provided"
        );
    }

    let mut results = Vec::new();
    for (_, feature) in discover_project_features(project_root)? {
        let fp = feature.file_path.to_string_lossy();
        for scenario in feature.all_scenarios() {
            if let Some(tag) = tag_filter
                && !scenario.tags.iter().any(|t| t == tag)
            {
                continue;
            }
            if let Some(nc) = name_contains
                && !scenario.name.to_lowercase().contains(&nc.to_lowercase())
            {
                continue;
            }
            if let Some(sc) = step_contains
                && !scenario
                    .steps
                    .iter()
                    .any(|s| s.text.to_lowercase().contains(&sc.to_lowercase()))
            {
                continue;
            }
            results.push(format!(
                "{}:{} | Scenario: {} | {} step(s)",
                fp,
                scenario.line_number,
                scenario.name,
                scenario.steps.len()
            ));
        }
    }

    if results.is_empty() {
        Ok("No scenarios matched the given filters.".into())
    } else {
        Ok(format!(
            "Found {} matching scenario(s):\n{}",
            results.len(),
            results.join("\n")
        ))
    }
}

fn execute_validate_feature(
    project_root: &Path,
    args_json: &str,
    generation: &mut HeadlessGenerationState,
) -> Result<String> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_path_opt = args.get("file_path").and_then(Value::as_str);

    let targets: Vec<(PathBuf, String)> = if let Some(fp) = file_path_opt {
        let (abs, _, _) = resolve_existing_feature(project_root, fp)?;
        let content = fs::read_to_string(&abs)?;
        vec![(abs, content)]
    } else {
        let paths = discover_feature_paths(project_root, true)?;
        let mut out = Vec::new();
        for p in paths {
            if let Ok(content) = fs::read_to_string(&p) {
                out.push((p, content));
            }
        }
        out
    };
    if targets.is_empty() {
        bail!("No matching Feature files in the discovered scope");
    }

    let mut issues = Vec::new();
    for (path, content) in &targets {
        let rel = path.strip_prefix(project_root).unwrap_or(path);
        issues.extend(teshi_agent::validator::validate_feature(content, rel));
        if issues.len() > 1000 {
            bail!(
                "More than 1000 validation issues; narrow the file scope. Validation is incomplete."
            );
        }
    }
    if issues.is_empty() {
        generation.stage = GenerationStage::Complete;
    }
    Ok(teshi_agent::validator::format_validation_result(&issues))
}

// ── Requirements & authoring pipeline tools ──────────────────────────────────

fn load_authoring(project_root: &Path) -> Result<Option<AuthoringArtifacts>> {
    let req_dir = teshi_engine::requirements_data_dir(None)?;
    Ok(load_authoring_artifacts(project_root, &req_dir)?.artifacts)
}

fn default_scope_for(
    store_id: Option<RequirementStoreId>,
    generation: &HeadlessGenerationState,
) -> Option<RequirementSourceScope> {
    if let Some(scope) = &generation.scope {
        return Some(scope.clone());
    }
    store_id.map(|store_id| RequirementSourceScope {
        store_id,
        iteration: RequirementIterationFilter::All,
        project_filter: RequirementProjectFilter::default(),
    })
}

fn execute_list_requirement_documents(
    project_root: &Path,
    generation: &HeadlessGenerationState,
) -> Result<String> {
    let Some(artifacts) = load_authoring(project_root)? else {
        return Ok("[]".into());
    };
    let Some(scope) = default_scope_for(artifacts.index.store_id.clone(), generation) else {
        return Ok("[]".into());
    };
    let metas = documents_in_scope(&artifacts.index, &scope).map_err(|err| anyhow!(err))?;
    let payload: Vec<Value> = metas
        .into_iter()
        .map(|meta| {
            serde_json::json!({
                "id": meta.id,
                "title": meta.title,
                "path": meta.path,
                "iteration": meta.iteration,
                "revision": meta.revision.as_str(),
            })
        })
        .collect();
    Ok(serde_json::to_string(&payload)?)
}

fn execute_read_requirement_document(
    project_root: &Path,
    args_json: &str,
    generation: &HeadlessGenerationState,
) -> Result<String> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let document_id = args
        .get("document_id")
        .and_then(Value::as_str)
        .context("missing 'document_id'")?
        .trim()
        .to_string();
    let Some(artifacts) = load_authoring(project_root)? else {
        bail!("requirement store is uninitialized");
    };
    let Some(scope) = default_scope_for(artifacts.index.store_id.clone(), generation) else {
        bail!("requirement store is uninitialized");
    };
    let store_id = match args.get("store_id").and_then(Value::as_str) {
        Some(raw) => RequirementStoreId::parse(raw).map_err(|e| anyhow!(e.to_string()))?,
        None => scope.store_id.clone(),
    };
    let document = read_document_in_scope(
        &artifacts.documents,
        &artifacts.index,
        &scope,
        &store_id,
        &document_id,
    )
    .map_err(|err| anyhow!(err))?;
    Ok(serde_json::to_string(&serde_json::json!({
        "document_id": document.meta.id,
        "store_id": scope.store_id.to_string(),
        "revision": document.meta.revision.as_str(),
        "iteration": document.meta.iteration,
        "path": document.meta.path,
        "markdown": document.body,
    }))?)
}

fn execute_submit_requirements(
    project_root: &Path,
    args_json: &str,
    generation: &mut HeadlessGenerationState,
) -> Result<String> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let feature_name = args
        .get("feature_name")
        .and_then(Value::as_str)
        .context("missing 'feature_name'")?
        .to_string();
    let description = args
        .get("description")
        .and_then(Value::as_str)
        .map(String::from);
    let scenario_descriptions: Vec<String> = args
        .get("scenario_descriptions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let tags: Vec<String> = args
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let loaded = load_authoring(project_root).ok().flatten();
    let default_store = loaded.as_ref().and_then(|a| a.index.store_id.clone());
    let mut source_refs = Vec::new();
    if let Some(items) = args.get("source_refs").and_then(Value::as_array) {
        for item in items {
            let document_id = item
                .get("document_id")
                .and_then(Value::as_str)
                .context("source_ref missing 'document_id'")?
                .trim()
                .to_string();
            let store_id = match item.get("store_id").and_then(Value::as_str) {
                Some(raw) => {
                    Some(RequirementStoreId::parse(raw).map_err(|e| anyhow!(e.to_string()))?)
                }
                None => default_store.clone(),
            };
            let document_revision = item
                .get("document_revision")
                .or_else(|| item.get("revision"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let range = item
                .get("range")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            source_refs.push(RequirementSourceRef {
                store_id,
                document_id,
                document_revision,
                range,
            });
        }
    }

    let requirement = Requirement {
        feature_name: feature_name.clone(),
        description,
        scenario_descriptions,
        source_refs,
        tags,
    };
    if !requirement.has_usable_sources() {
        bail!(
            "submit_requirements requires source_refs and/or scenario_descriptions (pasted text)"
        );
    }
    if !requirement.source_refs.is_empty() && generation.scope.is_none() {
        generation.scope = default_scope_for(default_store, generation);
    }
    if let (Some(artifacts), Some(scope)) = (loaded.as_ref(), generation.scope.as_ref())
        && !requirement.source_refs.is_empty()
    {
        revalidate_source_refs(
            &requirement.source_refs,
            scope,
            &artifacts.index,
            &artifacts.documents,
        )
        .map_err(|err| anyhow!(err))?;
    }

    generation.requirement = Some(requirement);
    generation.stage = match generation.review_policy {
        ReviewPolicy::Direct => GenerationStage::Planning,
        ReviewPolicy::Strict => GenerationStage::GeneratingTestPoints,
    };
    Ok(format!(
        "Requirements submitted for \"{feature_name}\". Proceed to propose_test_points or generate_plan."
    ))
}

fn execute_propose_test_points(
    project_root: &Path,
    args_json: &str,
    generation: &mut HeadlessGenerationState,
) -> Result<HeadlessToolOutcome> {
    if generation.review_policy == ReviewPolicy::Direct {
        bail!(
            "Direct (no-review) generation does not persist test points; call `generate_plan` directly instead"
        );
    }
    if generation.requirement.is_none()
        && !matches!(
            generation.stage,
            GenerationStage::GeneratingTestPoints | GenerationStage::ReviewingTestPoints
        )
    {
        bail!(
            "propose_test_points requires submitted requirements (call submit_requirements first)"
        );
    }

    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let items = args
        .get("test_points")
        .and_then(Value::as_array)
        .context("missing 'test_points' array")?;
    if items.is_empty() {
        bail!("propose_test_points requires at least one test point");
    }

    let artifacts = load_authoring(project_root)?;
    let scope = default_scope_for(
        artifacts.as_ref().and_then(|a| a.index.store_id.clone()),
        generation,
    );
    let submitted_refs = generation
        .requirement
        .as_ref()
        .map(|r| r.source_refs.clone())
        .unwrap_or_default();

    let mut test_points_collection = artifacts
        .as_ref()
        .map(|a| a.test_points.clone())
        .unwrap_or_default();
    let mut id_allocation_pool = test_points_collection.test_points.clone();
    let mut proposed = Vec::with_capacity(items.len());
    let mut seen_ids = HashSet::new();
    for item in items {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| next_test_point_id(&id_allocation_pool));
        if !seen_ids.insert(id.clone()) {
            bail!("propose_test_points contains duplicate id '{id}'");
        }
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .context("test point missing 'title'")?
            .trim()
            .to_string();
        let objective = item
            .get("objective")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let preconditions = item
            .get("preconditions")
            .and_then(Value::as_str)
            .map(String::from);
        let expected_outcomes = item
            .get("expected_outcomes")
            .and_then(Value::as_str)
            .map(String::from);
        let segments: Vec<String> = item
            .get("hierarchy_path")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_else(|| vec!["General".into()]);
        let hierarchy_path = HierarchyPath::new(segments);
        let requirement_links: Vec<RequirementLink> = item
            .get("requirement_links")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();

        let proposed_point = TestPoint {
            id,
            title,
            objective,
            preconditions,
            expected_outcomes,
            hierarchy_path,
            review_state: ReviewState::Approved,
            requirement_links,
            scenario_refs: Vec::new(),
        };
        id_allocation_pool.push(proposed_point.clone());
        proposed.push(proposed_point);
    }

    if let (Some(artifacts), Some(scope)) = (artifacts.as_ref(), scope.as_ref()) {
        validate_test_point_links_in_scope(&proposed, scope, &artifacts.index)
            .map_err(|err| anyhow!(err))?;
        if !submitted_refs.is_empty() {
            revalidate_source_refs(
                &submitted_refs,
                scope,
                &artifacts.index,
                &artifacts.documents,
            )
            .map_err(|err| anyhow!(err))?;
        }
    }

    let mut created_ids = Vec::with_capacity(proposed.len());
    for tp in proposed {
        created_ids.push(tp.id.clone());
        if let Some(existing) = test_points_collection
            .test_points
            .iter_mut()
            .find(|e| e.id == tp.id)
        {
            let mut replacement = tp;
            replacement.scenario_refs = std::mem::take(&mut existing.scenario_refs);
            *existing = replacement;
        } else {
            test_points_collection.test_points.push(tp);
        }
    }

    save_test_points(project_root, &test_points_collection)?;
    generation.stage = GenerationStage::ReviewingTestPoints;

    let tp_path = project_root
        .join(teshi_engine::DEFAULT_TESTPOINTS_DIR)
        .join("testpoints.json");
    Ok(HeadlessToolOutcome {
        result: Ok(format!(
            "Saved {} test point(s): {}",
            created_ids.len(),
            created_ids.join(", ")
        )),
        proposed_file_change: None,
        ui_hint: None,
        modified_files: vec![tp_path],
        observation_message: None,
        visual_observation: None,
    })
}

fn execute_generate_plan(
    project_root: &Path,
    args_json: &str,
    generation: &mut HeadlessGenerationState,
) -> Result<String> {
    if matches!(
        generation.stage,
        GenerationStage::Gathering | GenerationStage::Idle
    ) {
        bail!(
            "generate_plan requires submitted requirements first (current stage: {})",
            generation.stage.label()
        );
    }
    let plan: GenerationPlan = serde_json::from_str(args_json)
        .context("invalid plan JSON — expected a GenerationPlan object with a 'features' array")?;
    if plan.features.is_empty() {
        bail!("plan must include at least one feature");
    }
    for feature in &plan.features {
        validate_relative_feature_path(project_root, &feature.file_name)?;
        if let Some(raw) = feature
            .language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && GherkinLanguages::global().resolve(raw).is_none()
        {
            bail!(
                "unsupported Gherkin language '{raw}' in plan for '{}'",
                feature.file_name
            );
        }
        if feature.scenarios.is_empty() {
            bail!(
                "feature '{}' has no scenarios (each feature needs at least one)",
                feature.feature_name
            );
        }
    }
    let test_points = load_authoring(project_root)
        .ok()
        .flatten()
        .map(|a| a.test_points.test_points)
        .unwrap_or_default();
    if let Err(errors) =
        validate_plan_test_point_ids_with_policy(&plan, &test_points, generation.review_policy)
    {
        bail!("generate_plan rejected: {}", errors.join("; "));
    }
    generation.plan = Some(plan);
    generation.stage = GenerationStage::Writing;
    Ok(
        "Plan accepted. Now use `create_feature_file` and `insert_scenario` to generate the feature files."
            .into(),
    )
}

// ── Feature file mutation tools (disk-backed diff proposals) ─────────────────

fn execute_create_feature_file(
    project_root: &Path,
    args_json: &str,
    call_id: &str,
) -> Result<HeadlessToolOutcome> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_name = args
        .get("file_name")
        .and_then(Value::as_str)
        .context("missing 'file_name'")?;
    let feature_name = args
        .get("feature_name")
        .and_then(Value::as_str)
        .context("missing 'feature_name'")?;
    let explicit_language = match args.get("language") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().context("'language' must be a string")?),
    };
    let description: Vec<String> = args
        .get("description")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let tags: Vec<String> = args
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let background_steps: Vec<String> = args
        .get("background_steps")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let full_path = validate_relative_feature_path(project_root, file_name)?;
    if full_path.exists() || fs::symlink_metadata(&full_path).is_ok() {
        bail!("file already exists: {}", full_path.display());
    }

    let lang = explicit_language
        .and_then(|code| GherkinLanguages::global().resolve(code))
        .unwrap_or_else(|| GherkinLanguages::global().get("en"));
    let feature_kw = lang.primary_structural(StructuralType::Feature);
    let background_kw = lang.primary_structural(StructuralType::Background);

    let mut content = format!("# language: {}\n\n", lang.code);
    if !tags.is_empty() {
        content.push_str(&tags.join(" "));
        content.push('\n');
    }
    content.push_str(&format!("{feature_kw} {feature_name}\n"));
    for line in &description {
        content.push_str(&format!("  {line}\n"));
    }
    if !background_steps.is_empty() {
        content.push_str(&format!("\n  {background_kw}\n"));
        for step in &background_steps {
            content.push_str(&format!("    {step}\n"));
        }
    }

    let change = PendingFileChangeView {
        call_id: call_id.to_string(),
        description: format!("create feature file \"{file_name}\""),
        file_path: file_name.to_string(),
        absolute_path: full_path,
        project_root: project_root.to_path_buf(),
        is_new_file: true,
        old_content: String::new(),
        new_content: content,
    };

    Ok(HeadlessToolOutcome {
        result: Ok(format!("Created feature file \"{file_name}\"")),
        proposed_file_change: Some(change),
        ui_hint: None,
        modified_files: Vec::new(),
        observation_message: None,
        visual_observation: None,
    })
}

fn execute_insert_scenario(
    project_root: &Path,
    args_json: &str,
    call_id: &str,
) -> Result<HeadlessToolOutcome> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_path = args
        .get("file_path")
        .and_then(Value::as_str)
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(Value::as_str)
        .context("missing 'scenario_name'")?;
    let steps: Vec<String> = args
        .get("steps")
        .and_then(Value::as_array)
        .context("missing 'steps'")?
        .iter()
        .map(|v| v.as_str().unwrap_or("").to_string())
        .collect();
    if steps.is_empty() {
        bail!("at least one step is required");
    }
    let insert_after_line = args
        .get("insert_after_line")
        .and_then(Value::as_u64)
        .map(|n| n as usize);
    let tags: Vec<String> = args
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let test_point_ids: Vec<String> = args
        .get("test_point_ids")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let merged_tags = merge_scenario_tags(&tags, &test_point_ids);

    let (abs_path, rel_path, _) = resolve_existing_feature(project_root, file_path)?;
    let old_content = fs::read_to_string(&abs_path)?;
    let lang_code = GherkinLanguages::detect_from_content(&old_content);
    let lang = GherkinLanguages::global().get(lang_code);

    let examples = args.get("examples").and_then(Value::as_array);
    let is_outline = examples.is_some_and(|e| !e.is_empty());
    let header_kw = if is_outline {
        lang.primary_structural(StructuralType::ScenarioOutline)
    } else {
        lang.primary_structural(StructuralType::Scenario)
    };

    let mut block_lines = Vec::new();
    block_lines.push(String::new());
    if !merged_tags.is_empty() {
        block_lines.push(format!("  {}", merged_tags.join(" ")));
    }
    block_lines.push(format!("  {header_kw} {scenario_name}"));
    for step in &steps {
        block_lines.push(format!("    {step}"));
    }
    if let Some(example_tables) = examples {
        let examples_kw = lang.primary_structural(StructuralType::Examples);
        for table in example_tables {
            block_lines.push(String::new());
            block_lines.push(format!("    {examples_kw}"));
            if let Some(headers) = table.get("headers").and_then(Value::as_array) {
                let row: Vec<String> = headers
                    .iter()
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .collect();
                block_lines.push(format!("      | {} |", row.join(" | ")));
            }
            if let Some(rows) = table.get("rows").and_then(Value::as_array) {
                for r in rows {
                    if let Some(cells) = r.as_array() {
                        let vals: Vec<String> = cells
                            .iter()
                            .map(|v| v.as_str().unwrap_or("").to_string())
                            .collect();
                        block_lines.push(format!("      | {} |", vals.join(" | ")));
                    }
                }
            }
        }
    }

    let mut lines = read_feature_lines(&old_content);
    let insert_idx = insert_after_line.unwrap_or(lines.len()).min(lines.len());
    lines.splice(insert_idx..insert_idx, block_lines);
    let new_content = join_feature_lines(&lines, true);

    let change = PendingFileChangeView {
        call_id: call_id.to_string(),
        description: format!(
            "insert scenario \"{}\" into {rel_path}",
            short_name(scenario_name)
        ),
        file_path: rel_path.clone(),
        absolute_path: abs_path,
        project_root: project_root.to_path_buf(),
        is_new_file: false,
        old_content,
        new_content,
    };

    Ok(HeadlessToolOutcome {
        result: Ok(format!(
            "Inserted scenario \"{scenario_name}\" into {rel_path}"
        )),
        proposed_file_change: Some(change),
        ui_hint: None,
        modified_files: Vec::new(),
        observation_message: None,
        visual_observation: None,
    })
}

fn execute_update_step(
    project_root: &Path,
    args_json: &str,
    call_id: &str,
) -> Result<HeadlessToolOutcome> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_path = args
        .get("file_path")
        .and_then(Value::as_str)
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(Value::as_str)
        .context("missing 'scenario_name'")?;
    let step_index = args
        .get("step_index")
        .and_then(Value::as_u64)
        .context("missing 'step_index'")? as usize;
    let new_text = args
        .get("new_text")
        .and_then(Value::as_str)
        .context("missing 'new_text'")?;

    let (abs_path, rel_path, feature) = resolve_existing_feature(project_root, file_path)?;
    let scenario = feature
        .all_scenarios()
        .into_iter()
        .find(|s| s.name == scenario_name)
        .with_context(|| format!("scenario \"{scenario_name}\" not found in {rel_path}"))?;
    if step_index >= scenario.steps.len() {
        bail!(
            "step_index {step_index} is out of bounds (scenario \"{scenario_name}\" has {} step(s))",
            scenario.steps.len()
        );
    }
    let step = &scenario.steps[step_index];
    let row = step.line_number.saturating_sub(1);
    let old_content = fs::read_to_string(&abs_path)?;
    let mut lines = read_feature_lines(&old_content);
    let old_line = lines.get(row).context("step line out of range")?.clone();
    let trimmed = old_line.trim_start();
    let leading_ws = &old_line[..old_line.len().saturating_sub(trimmed.len())];
    lines[row] = format!("{leading_ws}{} {new_text}", step.keyword);
    let new_content = join_feature_lines(&lines, old_content.ends_with('\n') || !lines.is_empty());

    let change = PendingFileChangeView {
        call_id: call_id.to_string(),
        description: format!(
            "update step {step_index} in scenario \"{}\" in {rel_path}",
            short_name(scenario_name)
        ),
        file_path: rel_path.clone(),
        absolute_path: abs_path,
        project_root: project_root.to_path_buf(),
        is_new_file: false,
        old_content,
        new_content,
    };

    Ok(HeadlessToolOutcome {
        result: Ok(format!(
            "Updated step {step_index} in scenario \"{scenario_name}\" in {rel_path}"
        )),
        proposed_file_change: Some(change),
        ui_hint: None,
        modified_files: Vec::new(),
        observation_message: None,
        visual_observation: None,
    })
}

fn execute_delete_scenario(
    project_root: &Path,
    args_json: &str,
    call_id: &str,
) -> Result<HeadlessToolOutcome> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_path = args
        .get("file_path")
        .and_then(Value::as_str)
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(Value::as_str)
        .context("missing 'scenario_name'")?;

    let (abs_path, rel_path, feature) = resolve_existing_feature(project_root, file_path)?;
    let scenario = feature
        .all_scenarios()
        .into_iter()
        .find(|s| s.name == scenario_name)
        .with_context(|| format!("scenario \"{scenario_name}\" not found in {rel_path}"))?;
    let header_row = scenario.line_number.saturating_sub(1);

    let old_content = fs::read_to_string(&abs_path)?;
    let lang = GherkinLanguages::global().get(GherkinLanguages::detect_from_content(&old_content));
    let mut lines = read_feature_lines(&old_content);
    // Include any contiguous `@tag` lines directly above the Scenario header.
    let mut start_row = header_row;
    while start_row > 0 {
        let prev = lines[start_row - 1].trim_start();
        if prev.starts_with('@') {
            start_row -= 1;
        } else {
            break;
        }
    }
    let mut end_row = lines.len();
    for (i, line) in lines.iter().enumerate().skip(header_row + 1) {
        let trimmed = line.trim_start();
        if trimmed.starts_with('@')
            || lang
                .match_structural_prefix(trimmed)
                .is_some_and(|(_, st)| {
                    matches!(
                        st,
                        StructuralType::Scenario
                            | StructuralType::ScenarioOutline
                            | StructuralType::Rule
                            | StructuralType::Background
                    )
                })
        {
            end_row = i;
            break;
        }
    }
    lines.drain(start_row..end_row);
    let new_content = join_feature_lines(&lines, true);

    let change = PendingFileChangeView {
        call_id: call_id.to_string(),
        description: format!(
            "delete scenario \"{}\" from {rel_path}",
            short_name(scenario_name)
        ),
        file_path: rel_path.clone(),
        absolute_path: abs_path,
        project_root: project_root.to_path_buf(),
        is_new_file: false,
        old_content,
        new_content,
    };

    Ok(HeadlessToolOutcome {
        result: Ok(format!(
            "Deleted scenario \"{scenario_name}\" from {rel_path}"
        )),
        proposed_file_change: Some(change),
        ui_hint: None,
        modified_files: Vec::new(),
        observation_message: None,
        visual_observation: None,
    })
}

fn execute_rename_scenario(
    project_root: &Path,
    args_json: &str,
    call_id: &str,
) -> Result<HeadlessToolOutcome> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_path = args
        .get("file_path")
        .and_then(Value::as_str)
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(Value::as_str)
        .context("missing 'scenario_name'")?;
    let new_name = args
        .get("new_name")
        .and_then(Value::as_str)
        .context("missing 'new_name'")?;

    let (abs_path, rel_path, feature) = resolve_existing_feature(project_root, file_path)?;
    let scenario = feature
        .all_scenarios()
        .into_iter()
        .find(|s| s.name == scenario_name)
        .with_context(|| format!("scenario \"{scenario_name}\" not found in {rel_path}"))?;
    let row = scenario.line_number.saturating_sub(1);
    let old_content = fs::read_to_string(&abs_path)?;
    let lang = GherkinLanguages::global().get(GherkinLanguages::detect_from_content(&old_content));
    let mut lines = read_feature_lines(&old_content);
    let old_line = lines
        .get(row)
        .context("scenario line out of range")?
        .clone();
    let trimmed = old_line.trim_start();
    let leading_ws = &old_line[..old_line.len().saturating_sub(trimmed.len())];
    let keyword = lang
        .match_structural_prefix(trimmed)
        .map(|(kw, _)| kw)
        .unwrap_or_else(|| match scenario.kind {
            ScenarioKind::Scenario => lang.primary_structural(StructuralType::Scenario),
            ScenarioKind::ScenarioOutline => {
                lang.primary_structural(StructuralType::ScenarioOutline)
            }
        });
    lines[row] = format!("{leading_ws}{keyword} {new_name}");
    let new_content = join_feature_lines(&lines, true);

    let change = PendingFileChangeView {
        call_id: call_id.to_string(),
        description: format!("rename scenario \"{scenario_name}\" to \"{new_name}\" in {rel_path}"),
        file_path: rel_path.clone(),
        absolute_path: abs_path,
        project_root: project_root.to_path_buf(),
        is_new_file: false,
        old_content,
        new_content,
    };

    Ok(HeadlessToolOutcome {
        result: Ok(format!(
            "Renamed scenario \"{scenario_name}\" to \"{new_name}\" in {rel_path}"
        )),
        proposed_file_change: Some(change),
        ui_hint: None,
        modified_files: Vec::new(),
        observation_message: None,
        visual_observation: None,
    })
}

fn execute_reorder_steps(
    project_root: &Path,
    args_json: &str,
    call_id: &str,
) -> Result<HeadlessToolOutcome> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_path = args
        .get("file_path")
        .and_then(Value::as_str)
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(Value::as_str)
        .context("missing 'scenario_name'")?;
    let step_order: Vec<usize> = args
        .get("step_order")
        .and_then(Value::as_array)
        .context("missing 'step_order'")?
        .iter()
        .map(|v| {
            v.as_u64()
                .map(|n| n as usize)
                .context("step_order must be integers")
        })
        .collect::<Result<Vec<_>>>()?;

    let (abs_path, rel_path, feature) = resolve_existing_feature(project_root, file_path)?;
    let scenario = feature
        .all_scenarios()
        .into_iter()
        .find(|s| s.name == scenario_name)
        .with_context(|| format!("scenario \"{scenario_name}\" not found in {rel_path}"))?;
    let n = scenario.steps.len();
    // The splice below indexes the first and last step, so an empty scenario
    // must be rejected before an empty permutation trivially validates.
    if n == 0 {
        bail!("scenario \"{scenario_name}\" has no steps to reorder");
    }
    if step_order.len() != n {
        bail!(
            "step_order must be a permutation of 0..{n} (got {} values)",
            step_order.len()
        );
    }
    let mut seen = vec![false; n];
    for &idx in &step_order {
        if idx >= n {
            bail!("step index {idx} out of bounds (scenario has {n} steps)");
        }
        seen[idx] = true;
    }
    for (i, &was_seen) in seen.iter().enumerate() {
        if !was_seen {
            bail!("step_order is missing index {i} (must be a permutation)");
        }
    }

    let old_content = fs::read_to_string(&abs_path)?;
    let mut lines = read_feature_lines(&old_content);
    let start_row = scenario.steps[0].line_number.saturating_sub(1);
    let end_row = step_block_end(&scenario.steps, n - 1, &lines);
    let mut reordered = Vec::new();
    for &idx in &step_order {
        let block_start = scenario.steps[idx].line_number.saturating_sub(1);
        let block_end = step_block_end(&scenario.steps, idx, &lines);
        anyhow::ensure!(
            block_end <= lines.len() && block_start < block_end,
            "step block out of range"
        );
        reordered.extend(lines[block_start..block_end].iter().cloned());
    }
    lines.splice(start_row..end_row, reordered);
    let new_content = join_feature_lines(&lines, true);

    let change = PendingFileChangeView {
        call_id: call_id.to_string(),
        description: format!(
            "reorder steps in scenario \"{}\" in {rel_path}",
            short_name(scenario_name)
        ),
        file_path: rel_path.clone(),
        absolute_path: abs_path,
        project_root: project_root.to_path_buf(),
        is_new_file: false,
        old_content,
        new_content,
    };

    Ok(HeadlessToolOutcome {
        result: Ok(format!(
            "Reordered steps in scenario \"{scenario_name}\" in {rel_path}"
        )),
        proposed_file_change: Some(change),
        ui_hint: None,
        modified_files: Vec::new(),
        observation_message: None,
        visual_observation: None,
    })
}

// ── Test runner tool (delegates to `teshi run` NDJSON subprocess) ────────────

fn execute_run_tests(project_root: &Path, args_json: &str) -> Result<String> {
    use std::io::Read;

    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let feature_path_filter = args.get("feature_path").and_then(Value::as_str);
    let scenario_name_filter = args.get("scenario_name").and_then(Value::as_str);

    let exe = std::env::current_exe().context("resolve teshi executable for run_tests")?;
    let mut cmd = Command::new(exe);
    cmd.arg("run").current_dir(project_root);
    if let Some(fp) = feature_path_filter {
        let (abs, _, _) = resolve_existing_feature(project_root, fp)?;
        cmd.arg(abs);
    } else {
        cmd.arg(project_root);
    }
    if let Some(scenario) = scenario_name_filter {
        cmd.args(["--scenario", scenario]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("spawn `teshi run` subprocess")?;
    let stdout = child.stdout.take().context("capture run_tests stdout")?;
    let stderr_pipe = child.stderr.take();
    // Drain stderr concurrently so the child never deadlocks on a full pipe buffer.
    let stderr_handle = std::thread::spawn(move || -> String {
        let Some(mut pipe) = stderr_pipe else {
            return String::new();
        };
        let mut buf = Vec::new();
        let _ = pipe.by_ref().take(64 * 1024).read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let mut passed = 0u32;
    let mut failed = 0u32;
    let mut skipped = 0u32;
    let mut blocked = 0u32;
    let mut total = 0u32;
    let mut runner_error: Option<String> = None;
    let mut details = Vec::new();

    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(evt) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match evt.get("type").and_then(Value::as_str) {
            Some("start_run") => {
                total = evt.get("total").and_then(Value::as_u64).unwrap_or(0) as u32;
            }
            Some("case_passed") => {
                passed += 1;
                let id = evt.get("case_id").and_then(Value::as_str).unwrap_or("");
                let ms = evt.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
                details.push(format!("  PASS  {id} ({ms}ms)"));
            }
            Some("case_failed") => {
                failed += 1;
                let id = evt.get("case_id").and_then(Value::as_str).unwrap_or("");
                let ms = evt.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
                let msg = evt
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("failed");
                details.push(format!("  FAIL  {id} ({ms}ms): {msg}"));
            }
            Some("case_skipped") => {
                skipped += 1;
                let id = evt.get("case_id").and_then(Value::as_str).unwrap_or("");
                let reason = evt
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                details.push(format!("  SKIP  {id}: {reason}"));
            }
            Some("case_blocked") => {
                blocked += 1;
                let id = evt.get("case_id").and_then(Value::as_str).unwrap_or("");
                let reason = evt
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("blocked");
                details.push(format!("  BLOCK {id}: {reason}"));
            }
            Some("runner_error") => {
                let message = evt
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("runner error");
                runner_error = Some(message.to_string());
                details.push(format!("  ERROR runner: {message}"));
            }
            _ => {}
        }
    }
    let exit_status = child.wait().context("wait for `teshi run` subprocess")?;
    let stderr_text = stderr_handle.join().unwrap_or_default();
    if let Some(err) = runner_error {
        bail!("test runner error: {err}");
    }
    if total == 0 {
        total = passed + failed + skipped + blocked;
    }
    if total == 0 && !exit_status.success() {
        let trimmed = stderr_text.trim();
        if trimmed.is_empty() {
            bail!("test runner exited with status {exit_status} and produced no test results");
        }
        bail!("test runner failed ({exit_status}): {trimmed}");
    }
    Ok(format!(
        "Test run complete: {passed} passed, {failed} failed, {skipped} skipped, {blocked} blocked out of {total} total.\n\nDetails:\n{}",
        details.join("\n")
    ))
}

// ── Browser automation tools (direct BrowserOperations client) ───────────────

fn resolve_browser_ws_url(project_root: &Path) -> Result<String> {
    if let Ok(url) = std::env::var("TESHI_BROWSER_WS_URL")
        && !url.trim().is_empty()
    {
        return Ok(url);
    }
    let endpoint_file = project_root.join(".teshi").join("cdp-endpoint.json");
    let raw = fs::read_to_string(&endpoint_file).with_context(|| {
        format!(
            "no browser sidecar connected (missing {})",
            endpoint_file.display()
        )
    })?;
    let parsed: Value = serde_json::from_str(&raw).context("parse cdp-endpoint.json")?;
    parsed
        .get("ws_url")
        .and_then(Value::as_str)
        .map(String::from)
        .context("cdp-endpoint.json missing ws_url")
}

fn execute_typed_browser_with_client<T>(
    project_root: &Path,
    run: impl FnOnce(&BrowserOperations, BrowserTarget, String) -> Result<T>,
) -> Result<T> {
    let ws_url = resolve_browser_ws_url(project_root)?;
    let client = BrowserOperations::new(ws_url, Duration::from_secs(30))
        .with_caller_label("teshi-daemon-agent")
        .with_project_root(project_root.to_string_lossy());
    let sessions = client
        .execute(&BrowserOperation::ListBrowserSessions)?
        .payload;
    let records = sessions
        .get("sessions")
        .and_then(Value::as_array)
        .context("browser session discovery returned no sessions array")?;
    let eligible: Vec<_> = records
        .iter()
        .filter(|r| r.get("health").and_then(Value::as_str) == Some("ready"))
        .collect();
    if eligible.len() != 1 {
        bail!(
            "browser tool requires exactly one ready Profile; found {}",
            eligible.len()
        );
    }
    let record = eligible[0];
    let instance_id = record
        .pointer("/identity/extension_instance_id")
        .and_then(Value::as_str)
        .context("browser session missing extension identity")?
        .to_string();
    let tab = record
        .get("windows")
        .and_then(Value::as_array)
        .and_then(|windows| {
            windows.iter().find_map(|window| {
                let window_id = window.get("id")?.as_i64()?;
                window
                    .get("tabs")?
                    .as_array()?
                    .iter()
                    .find(|t| t.get("active").and_then(Value::as_bool) == Some(true))
                    .and_then(|t| Some((window_id, t.get("id")?.as_i64()?)))
            })
        })
        .context("ready browser session has no active tab")?;
    let target = BrowserTarget {
        extension_instance_id: instance_id.clone(),
        window_id: tab.0,
        tab_id: tab.1,
    };
    let lease = client
        .execute(&BrowserOperation::AcquireBrowserLease {
            extension_instance_id: instance_id.clone(),
            owner_label: "teshi-daemon-agent".into(),
            ttl_secs: 30,
        })?
        .payload;
    let lease_token = lease
        .get("lease_token")
        .and_then(Value::as_str)
        .or_else(|| lease.pointer("/lease/lease_token").and_then(Value::as_str))
        .context("browser lease response missing token")?
        .to_string();
    let result = run(&client, target, lease_token.clone());
    let _ = client.execute(&BrowserOperation::ReleaseBrowserLease {
        extension_instance_id: instance_id,
        lease_token,
    });
    result
}

fn execute_typed_browser_operation(
    project_root: &Path,
    build: impl FnOnce(BrowserTarget, String) -> BrowserOperation,
) -> Result<Value> {
    execute_typed_browser_with_client(project_root, |client, target, lease_token| {
        Ok(client.execute(&build(target, lease_token))?.payload)
    })
}

fn execute_browser_snapshot(project_root: &Path) -> Result<String> {
    let response = execute_typed_browser_operation(project_root, |target, lease_token| {
        BrowserOperation::GetPageSnapshot {
            target,
            lease_token,
        }
    })?;
    Ok(serde_json::to_string_pretty(&response)?)
}

fn execute_observe_page(project_root: &Path) -> Result<HeadlessToolOutcome> {
    let screenshot =
        execute_typed_browser_with_client(project_root, |client, target, lease_token| {
            client.capture_viewport_png(target, lease_token)
        })?;
    let mut note = String::from(
        "[Browser visual observation]\nCurrent viewport after the requested observation.",
    );
    if let Some(url) = &screenshot.url {
        note.push_str(&format!("\nURL: {url}"));
    }
    if let Some(title) = &screenshot.title {
        note.push_str(&format!("\nTitle: {title}"));
    }
    Ok(HeadlessToolOutcome {
        result: Ok("Visual observation captured successfully.".into()),
        proposed_file_change: None,
        ui_hint: None,
        modified_files: Vec::new(),
        observation_message: Some(note),
        visual_observation: Some(screenshot),
    })
}

fn execute_browser_click(project_root: &Path, args_json: &str) -> Result<String> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let ref_id = args
        .get("ref")
        .and_then(Value::as_str)
        .context("missing 'ref'")?;
    let reference = if ref_id.starts_with('@') {
        ref_id.to_string()
    } else {
        format!("@{ref_id}")
    };
    let response = execute_typed_browser_operation(project_root, |target, lease_token| {
        BrowserOperation::ExecuteBrowserAction {
            target,
            lease_token,
            action: BrowserAction::Click,
            element: BrowserElementInput {
                reference: Some(reference),
                ..Default::default()
            },
            value: None,
            files: vec![],
            wait: None,
            timeout_ms: 15_000,
            focus: false,
            monitor: false,
        }
    })?;
    Ok(serde_json::to_string_pretty(&response)?)
}

fn execute_browser_type(project_root: &Path, args_json: &str) -> Result<String> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let ref_id = args
        .get("ref")
        .and_then(Value::as_str)
        .context("missing 'ref'")?;
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .context("missing 'text'")?;
    let reference = if ref_id.starts_with('@') {
        ref_id.to_string()
    } else {
        format!("@{ref_id}")
    };
    let response = execute_typed_browser_operation(project_root, |target, lease_token| {
        BrowserOperation::ExecuteBrowserAction {
            target,
            lease_token,
            action: BrowserAction::Type,
            element: BrowserElementInput {
                reference: Some(reference),
                ..Default::default()
            },
            value: Some(text.to_string()),
            files: vec![],
            wait: None,
            timeout_ms: 15_000,
            focus: false,
            monitor: false,
        }
    })?;
    Ok(serde_json::to_string_pretty(&response)?)
}

fn execute_browser_assert(project_root: &Path, args_json: &str) -> Result<String> {
    let args: Value = serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let condition_type = args
        .get("condition_type")
        .and_then(Value::as_str)
        .context("missing 'condition_type'")?;
    let value = args
        .get("value")
        .and_then(Value::as_str)
        .context("missing 'value'")?;
    let snap = execute_typed_browser_operation(project_root, |target, lease_token| {
        BrowserOperation::GetPageSnapshot {
            target,
            lease_token,
        }
    })?;
    match condition_type {
        "text_visible" => {
            if let Some(elements) = snap.get("interactive_elements").and_then(Value::as_array) {
                for el in elements {
                    if el
                        .get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|t| t.contains(value))
                    {
                        return Ok(format!("assertion passed: text '{value}' found on page"));
                    }
                    if el
                        .get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.contains(value))
                    {
                        return Ok(format!(
                            "assertion passed: accessible name '{value}' found on page"
                        ));
                    }
                }
            }
            Ok(format!(
                "assertion failed: text '{value}' not found on page"
            ))
        }
        "url_match" => {
            if let Some(url) = snap.get("url").and_then(Value::as_str) {
                if url.contains(value) || url.starts_with(value) {
                    return Ok(format!("assertion passed: URL '{url}' contains '{value}'"));
                }
                return Ok(format!(
                    "assertion failed: URL '{url}' does not contain '{value}'"
                ));
            }
            Ok("assertion failed: could not get current URL".into())
        }
        other => bail!("unknown condition_type: {other}"),
    }
}

fn execute_browser_go_back(project_root: &Path) -> Result<String> {
    let response = execute_typed_browser_operation(project_root, |target, lease_token| {
        BrowserOperation::GoBackBrowser {
            target,
            lease_token,
            timeout_ms: 15_000,
        }
    })?;
    Ok(serde_json::to_string_pretty(&response)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: "call-1".into(),
            name: name.into(),
            arguments: args.to_string(),
            execution_duration_ms: None,
        }
    }

    #[test]
    fn test_headless_project_read_search_validate_and_ui_hints() {
        let dir = tempfile::tempdir().unwrap();
        let feature_path = dir.path().join("login.feature");
        fs::write(
            &feature_path,
            "Feature: Login\n\n  @smoke\n  Scenario: Valid login\n    Given a user\n    When they log in\n    Then they see dashboard\n",
        )
        .unwrap();
        let mut generation = HeadlessGenerationState::default();

        let info = execute_tool(
            dir.path(),
            dir.path(),
            &call("get_project_info", serde_json::json!({})),
            &mut generation,
        );
        assert!(info.result.as_ref().unwrap().contains("Feature files: 1"));

        let content = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "get_feature_content",
                serde_json::json!({ "file_path": "login.feature" }),
            ),
            &mut generation,
        );
        assert!(content.result.as_ref().unwrap().contains("Valid login"));

        let search = execute_tool(
            dir.path(),
            dir.path(),
            &call("search_features", serde_json::json!({ "tag": "@smoke" })),
            &mut generation,
        );
        assert!(search.result.as_ref().unwrap().contains("Valid login"));

        let valid = execute_tool(
            dir.path(),
            dir.path(),
            &call("validate_feature", serde_json::json!({})),
            &mut generation,
        );
        assert!(valid.result.is_ok());

        let hint = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "highlight_mindmap_nodes",
                serde_json::json!({
                    "match_condition": { "type": "step_contains", "text": "log in" },
                    "color": "yellow"
                }),
            ),
            &mut generation,
        );
        assert!(hint.result.is_ok());
        assert_eq!(
            hint.ui_hint,
            Some(UiHint::HighlightMindmapNodes {
                step_contains: "log in".into(),
                color: "yellow".into()
            })
        );
    }

    #[test]
    fn test_headless_feature_mutations_produce_valid_diffs_and_apply_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let mut generation = HeadlessGenerationState::default();

        // 1. Create feature file
        let created = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "create_feature_file",
                serde_json::json!({
                    "file_name": "features/cart.feature",
                    "feature_name": "Shopping Cart"
                }),
            ),
            &mut generation,
        );
        let change = created
            .proposed_file_change
            .expect("expected proposed change");
        assert!(change.is_new_file);
        apply_file_change_to_disk(&change).unwrap();
        assert!(dir.path().join("features/cart.feature").is_file());

        // 2. Insert scenario
        let inserted = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "insert_scenario",
                serde_json::json!({
                    "file_path": "features/cart.feature",
                    "scenario_name": "Add item",
                    "steps": ["Given an empty cart", "When I add milk", "Then cart has 1 item"]
                }),
            ),
            &mut generation,
        );
        let change = inserted.proposed_file_change.unwrap();
        apply_file_change_to_disk(&change).unwrap();

        // 3. Update step & rename scenario
        let updated = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "update_step",
                serde_json::json!({
                    "file_path": "features/cart.feature",
                    "scenario_name": "Add item",
                    "step_index": 1,
                    "new_text": "I add oat milk"
                }),
            ),
            &mut generation,
        );
        apply_file_change_to_disk(&updated.proposed_file_change.unwrap()).unwrap();

        let renamed = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "rename_scenario",
                serde_json::json!({
                    "file_path": "features/cart.feature",
                    "scenario_name": "Add item",
                    "new_name": "Add oat milk"
                }),
            ),
            &mut generation,
        );
        apply_file_change_to_disk(&renamed.proposed_file_change.unwrap()).unwrap();

        let disk = fs::read_to_string(dir.path().join("features/cart.feature")).unwrap();
        assert!(disk.contains("Scenario: Add oat milk"));
        assert!(disk.contains("When I add oat milk"));

        // 4. Reject path traversal and symlink escapes
        let bad = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "create_feature_file",
                serde_json::json!({
                    "file_name": "../escape.feature",
                    "feature_name": "Escape"
                }),
            ),
            &mut generation,
        );
        assert!(bad.result.is_err());

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            let link_path = dir.path().join("linked_out");
            std::os::unix::fs::symlink(outside.path(), &link_path).unwrap();
            let escaped = execute_tool(
                dir.path(),
                dir.path(),
                &call(
                    "create_feature_file",
                    serde_json::json!({
                        "file_name": "linked_out/escape.feature",
                        "feature_name": "Symlink Escape"
                    }),
                ),
                &mut generation,
            );
            assert!(
                escaped.result.is_err(),
                "symlinked subdir outside project_root must be rejected"
            );
        }
    }

    #[test]
    fn test_reorder_steps_rejects_empty_scenario_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("empty.feature"),
            "Feature: Empty\n\n  Scenario: Nothing yet\n",
        )
        .unwrap();
        let outcome = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "reorder_steps",
                serde_json::json!({
                    "file_path": "empty.feature",
                    "scenario_name": "Nothing yet",
                    "step_order": []
                }),
            ),
            &mut HeadlessGenerationState::default(),
        );
        let error = outcome.result.expect_err("empty scenario must be rejected");
        assert!(error.contains("no steps"), "unexpected error: {error}");
    }

    #[test]
    fn test_propose_test_points_allocates_ids_without_colliding_or_dropping_refs() {
        let dir = tempfile::tempdir().unwrap();
        let mut generation = HeadlessGenerationState::default();
        let submitted = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "submit_requirements",
                serde_json::json!({
                    "feature_name": "Auth",
                    "scenario_descriptions": ["login"]
                }),
            ),
            &mut generation,
        );
        assert!(submitted.result.is_ok(), "{:?}", submitted.result);

        teshi_engine::save_test_points(
            dir.path(),
            &teshi_core::authoring::TestPointsFile {
                version: 1,
                test_points: vec![
                    TestPoint {
                        id: "tp-002".into(),
                        title: "Second".into(),
                        objective: String::new(),
                        preconditions: None,
                        expected_outcomes: None,
                        hierarchy_path: HierarchyPath::new(vec!["Auth".into()]),
                        review_state: ReviewState::Approved,
                        requirement_links: Vec::new(),
                        scenario_refs: Vec::new(),
                    },
                    TestPoint {
                        id: "tp-003".into(),
                        title: "Third".into(),
                        objective: String::new(),
                        preconditions: None,
                        expected_outcomes: None,
                        hierarchy_path: HierarchyPath::new(vec!["Auth".into()]),
                        review_state: ReviewState::Approved,
                        requirement_links: Vec::new(),
                        scenario_refs: vec![teshi_core::authoring::ScenarioRef {
                            feature_path: "auth.feature".into(),
                            scenario_name: Some("Login".into()),
                            scenario_line: Some(4),
                        }],
                    },
                ],
            },
        )
        .unwrap();

        let allocated = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "propose_test_points",
                serde_json::json!({
                    "test_points": [{ "title": "Fourth", "hierarchy_path": ["Auth"] }]
                }),
            ),
            &mut generation,
        );
        assert!(allocated.result.is_ok(), "{:?}", allocated.result);
        let saved = load_authoring(dir.path())
            .unwrap()
            .expect("test points should load")
            .test_points;
        let ids: Vec<&str> = saved.test_points.iter().map(|tp| tp.id.as_str()).collect();
        assert_eq!(ids, ["tp-002", "tp-003", "tp-4"]);

        let replaced = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "propose_test_points",
                serde_json::json!({
                    "test_points": [{
                        "id": "tp-003",
                        "title": "Third updated",
                        "hierarchy_path": ["Auth"]
                    }]
                }),
            ),
            &mut generation,
        );
        assert!(replaced.result.is_ok(), "{:?}", replaced.result);
        let saved = load_authoring(dir.path())
            .unwrap()
            .expect("test points should load")
            .test_points;
        let third = saved
            .test_points
            .iter()
            .find(|tp| tp.id == "tp-003")
            .expect("tp-003");
        assert_eq!(third.title, "Third updated");
        assert_eq!(third.scenario_refs.len(), 1);
        assert_eq!(
            third.scenario_refs[0].scenario_name.as_deref(),
            Some("Login")
        );
    }

    #[test]
    fn test_reorder_steps_preserves_doc_strings_and_data_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("docs.feature");
        fs::write(
            &path,
            "Feature: Docs\n\n  Scenario: Mixed\n    Given a cart\n      \"\"\"\n      empty\n      \"\"\"\n    When I add milk\n      | item |\n      | milk |\n    Then I see milk\n",
        )
        .unwrap();
        let outcome = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "reorder_steps",
                serde_json::json!({
                    "file_path": "docs.feature",
                    "scenario_name": "Mixed",
                    "step_order": [1, 0, 2]
                }),
            ),
            &mut HeadlessGenerationState::default(),
        );
        let change = outcome
            .proposed_file_change
            .expect("reorder must produce a diff");
        apply_file_change_to_disk(&change).unwrap();
        let disk = fs::read_to_string(&path).unwrap();
        assert!(
            disk.contains("When I add milk\n      | item |\n      | milk |"),
            "data table must move with its step:\n{disk}"
        );
        assert!(
            disk.contains("Given a cart\n      \"\"\"\n      empty\n      \"\"\""),
            "doc string must move with its step:\n{disk}"
        );
        assert!(
            disk.contains("Then I see milk"),
            "final step must be preserved:\n{disk}"
        );
        let when_pos = disk.find("When I add milk").unwrap();
        let given_pos = disk.find("Given a cart").unwrap();
        let then_pos = disk.find("Then I see milk").unwrap();
        assert!(when_pos < given_pos && given_pos < then_pos, "{disk}");
    }

    #[test]
    fn test_create_feature_file_rejects_non_feature_paths() {
        let dir = tempfile::tempdir().unwrap();
        for file_name in [
            "build.rs",
            ".github/workflows/ci.yml",
            ".feature",
            "nested/.feature",
            "bad\0name.feature",
        ] {
            let outcome = execute_tool(
                dir.path(),
                dir.path(),
                &call(
                    "create_feature_file",
                    serde_json::json!({ "file_name": file_name, "feature_name": "X" }),
                ),
                &mut HeadlessGenerationState::default(),
            );
            assert!(
                outcome.result.is_err() && outcome.proposed_file_change.is_none(),
                "{file_name:?} must be rejected"
            );
        }
        assert!(!dir.path().join("build.rs").exists());
    }

    #[test]
    fn test_apply_file_change_refuses_stale_proposals() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cart.feature");
        fs::write(
            &path,
            "Feature: Cart\n\n  Scenario: Add\n    Given an empty cart\n",
        )
        .unwrap();
        let renamed = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "rename_scenario",
                serde_json::json!({
                    "file_path": "cart.feature",
                    "scenario_name": "Add",
                    "new_name": "Add item"
                }),
            ),
            &mut HeadlessGenerationState::default(),
        );
        let change = renamed.proposed_file_change.expect("rename proposal");

        // The user edits the file while the proposal waits for approval.
        let user_edit = "Feature: Cart\n\n  Scenario: Add\n    Given a cart with milk\n";
        fs::write(&path, user_edit).unwrap();
        let error = apply_file_change_to_disk(&change).expect_err("stale edit must be refused");
        assert!(error.to_string().contains("changed on disk"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), user_edit);

        let created = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "create_feature_file",
                serde_json::json!({ "file_name": "late.feature", "feature_name": "Late" }),
            ),
            &mut HeadlessGenerationState::default(),
        );
        let create = created.proposed_file_change.expect("create proposal");
        fs::write(dir.path().join("late.feature"), "Feature: Mine\n").unwrap();
        assert!(apply_file_change_to_disk(&create).is_err());
        assert_eq!(
            fs::read_to_string(dir.path().join("late.feature")).unwrap(),
            "Feature: Mine\n",
            "a file created meanwhile must not be overwritten"
        );
    }

    #[test]
    fn test_delete_scenario_in_rule_cleans_own_tags_and_preserves_following_tags() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rules.feature");
        fs::write(
            &path,
            "Feature: Rules\n\n  Rule: Pricing\n    @first\n    Scenario: First\n      Given one\n\n    @second\n    Scenario: Second\n      Given two\n",
        )
        .unwrap();
        let mut generation = HeadlessGenerationState::default();

        let renamed = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "rename_scenario",
                serde_json::json!({
                    "file_path": "rules.feature",
                    "scenario_name": "First",
                    "new_name": "First Renamed"
                }),
            ),
            &mut generation,
        );
        let rename_change = renamed
            .proposed_file_change
            .expect("rename inside Rule must succeed");
        apply_file_change_to_disk(&rename_change).unwrap();

        let deleted = execute_tool(
            dir.path(),
            dir.path(),
            &call(
                "delete_scenario",
                serde_json::json!({
                    "file_path": "rules.feature",
                    "scenario_name": "First Renamed"
                }),
            ),
            &mut generation,
        );
        let delete_change = deleted
            .proposed_file_change
            .expect("delete inside Rule must succeed");
        apply_file_change_to_disk(&delete_change).unwrap();

        let disk = fs::read_to_string(&path).unwrap();
        assert!(
            !disk.contains("@first"),
            "deleted scenario tag must be removed:\n{disk}"
        );
        assert!(
            disk.contains("Rule: Pricing"),
            "parent Rule must stay intact:\n{disk}"
        );
        assert!(
            disk.contains("@second"),
            "following scenario tag must be preserved:\n{disk}"
        );
        assert!(
            disk.contains("Scenario: Second"),
            "following scenario must be preserved:\n{disk}"
        );
    }
}
