//! Agent module: tool definitions and execution for LLM function calling.
//!
//! Tools defined here can be registered with the LLM so it can inspect project
//! state and modify editor content. Read-only tools return results immediately;
//! file-modifying tools (e.g. `insert_scenario`) queue changes for user confirmation.

use anyhow::{Context, Result};
use std::collections::HashSet;

use crate::app::{AgentMutation, AgentPendingChange};
use crate::cli::browser_endpoint::{read_cdp_endpoint, resolve_browser_project_root};
use teshi_core::gherkin_lang::{GherkinLanguages, StructuralType};
use unicode_width::UnicodeWidthStr;

// Browser tool helpers
fn browser_client(project_root: &std::path::Path) -> Result<teshi_engine::BrowserOperations> {
    use std::time::Duration;

    let project_root = resolve_browser_project_root(project_root)?;
    let endpoint = read_cdp_endpoint(&project_root)?;
    Ok(
        teshi_engine::BrowserOperations::new(endpoint.ws_url, Duration::from_secs(30))
            .with_caller_label("teshi-tui-agent")
            .with_project_root(project_root.to_string_lossy()),
    )
}

fn execute_typed_browser_operation(
    project_root: &std::path::Path,
    build: impl FnOnce(teshi_engine::BrowserTarget, String) -> teshi_engine::BrowserOperation,
) -> Result<serde_json::Value> {
    let client = browser_client(project_root).map_err(|error| {
        anyhow::anyhow!(
            "no browser sidecar connected; start Embedded or connect Chrome first: {error}"
        )
    })?;
    let sessions = client
        .execute(&teshi_engine::BrowserOperation::ListBrowserSessions)?
        .payload;
    let records = sessions
        .get("sessions")
        .and_then(serde_json::Value::as_array)
        .context("browser session discovery returned no sessions array")?;
    let eligible: Vec<_> = records
        .iter()
        .filter(|record| record.get("health").and_then(|value| value.as_str()) == Some("ready"))
        .collect();
    if eligible.len() != 1 {
        anyhow::bail!(
            "legacy browser agent tool requires exactly one ready Profile; found {}. Use the typed CLI/MCP surface for explicit multi-Profile targeting",
            eligible.len()
        );
    }
    let record = eligible[0];
    let instance_id = record
        .pointer("/identity/extension_instance_id")
        .and_then(serde_json::Value::as_str)
        .context("browser session missing extension identity")?
        .to_string();
    let tab = record
        .get("windows")
        .and_then(serde_json::Value::as_array)
        .and_then(|windows| {
            windows.iter().find_map(|window| {
                let window_id = window.get("id")?.as_i64()?;
                window
                    .get("tabs")?
                    .as_array()?
                    .iter()
                    .find(|tab| tab.get("active").and_then(|value| value.as_bool()) == Some(true))
                    .and_then(|tab| Some((window_id, tab.get("id")?.as_i64()?)))
            })
        })
        .context("ready browser session has no active tab")?;
    let target = teshi_engine::BrowserTarget {
        extension_instance_id: instance_id.clone(),
        window_id: tab.0,
        tab_id: tab.1,
    };
    let lease = client
        .execute(&teshi_engine::BrowserOperation::AcquireBrowserLease {
            extension_instance_id: instance_id.clone(),
            owner_label: "teshi-tui-agent".into(),
            ttl_secs: 30,
        })?
        .payload;
    let lease_token = lease
        .get("lease_token")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            lease
                .pointer("/lease/lease_token")
                .and_then(serde_json::Value::as_str)
        })
        .context("browser lease response missing token")?
        .to_string();
    let result = client.execute(&build(target, lease_token.clone()));
    let _ = client.execute(&teshi_engine::BrowserOperation::ReleaseBrowserLease {
        extension_instance_id: instance_id,
        lease_token,
    });
    Ok(result?.payload)
}

/// Execute a named tool with the given JSON arguments and return the result
/// as plain text for the LLM.
///
/// `tool_call_id` is the unique identifier from the LLM tool-call request —
/// needed so high-risk tools like `insert_scenario` can associate a pending
/// change with the correct tool result.
fn execute_tool_impl(
    app: &mut crate::app::App,
    name: &str,
    args_json: &str,
    tool_call_id: &str,
    agent_idx: usize,
) -> Result<String> {
    let is_project_scoped_tool = matches!(
        name,
        "get_project_info"
            | "highlight_mindmap_nodes"
            | "apply_mindmap_filter"
            | "get_feature_content"
            | "insert_scenario"
            | "update_step"
            | "create_feature_file"
            | "delete_scenario"
            | "rename_scenario"
            | "reorder_steps"
            | "search_features"
            | "run_tests"
            | "list_requirement_documents"
            | "read_requirement_document"
            | "submit_requirements"
            | "propose_test_points"
            | "generate_plan"
            | "validate_feature"
    );
    if is_project_scoped_tool && !app.agent_matches_active_project(agent_idx) {
        let bound = app.agent_dir(agent_idx).display();
        let active = app.project.root_dir.display();
        anyhow::bail!(
            "Tool '{name}' operates on the active project ({active}), but this conversation is bound to {bound}. Switch back to that workspace/project to run project-scoped Teshi tools."
        );
    }
    if matches!(
        name,
        "get_feature_content"
            | "insert_scenario"
            | "update_step"
            | "delete_scenario"
            | "rename_scenario"
            | "reorder_steps"
    ) {
        let args: serde_json::Value =
            serde_json::from_str(args_json).context("invalid JSON arguments")?;
        if let Some(path) = args.get("file_path").and_then(|value| value.as_str()) {
            app.ensure_tool_feature(path)?;
        }
    }
    match name {
        "get_project_info" => execute_get_project_info(app),
        "get_workspace_info" => execute_get_workspace_info(app, agent_idx),
        "highlight_mindmap_nodes" => execute_highlight_mindmap_nodes(app, args_json),
        "apply_mindmap_filter" => execute_apply_mindmap_filter(app, args_json),
        "get_feature_content" => execute_get_feature_content(app, args_json),
        "insert_scenario" => execute_insert_scenario(app, args_json, tool_call_id, agent_idx),
        "update_step" => execute_update_step(app, args_json, tool_call_id, agent_idx),
        "create_feature_file" => {
            execute_create_feature_file(app, args_json, tool_call_id, agent_idx)
        }
        "delete_scenario" => execute_delete_scenario(app, args_json, tool_call_id, agent_idx),
        "rename_scenario" => execute_rename_scenario(app, args_json, tool_call_id, agent_idx),
        "reorder_steps" => execute_reorder_steps(app, args_json, tool_call_id, agent_idx),
        "search_features" => execute_search_features(app, args_json),
        "run_tests" => execute_run_tests(app, args_json),
        "list_requirement_documents" => execute_list_requirement_documents(app),
        "read_requirement_document" => execute_read_requirement_document(app, args_json),
        "submit_requirements" => execute_submit_requirements(app, args_json),
        "propose_test_points" => execute_propose_test_points(app, args_json),
        "generate_plan" => execute_generate_plan(app, args_json),
        "validate_feature" => execute_validate_feature(app, args_json),
        // Browser agent exploration tools
        "observe_page" => execute_observe_page(app, agent_idx),
        "browser_snapshot" => execute_browser_snapshot(app),
        "browser_click" => execute_browser_click(app, args_json),
        "browser_type" => execute_browser_type(app, args_json),
        "browser_assert" => execute_browser_assert(app, args_json),
        "browser_go_back" => execute_browser_go_back(app),
        _ => anyhow::bail!("unknown tool: {name}"),
    }
}

impl teshi_agent::AgentHost for crate::app::App {
    fn execute_tool(
        &mut self,
        name: &str,
        args_json: &str,
        tool_call_id: &str,
        agent_idx: usize,
    ) -> Result<String> {
        execute_tool_impl(self, name, args_json, tool_call_id, agent_idx)
    }
}

fn execute_highlight_mindmap_nodes(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let cond = args
        .get("match_condition")
        .context("missing 'match_condition'")?
        .as_object()
        .context("'match_condition' must be an object")?;
    let cond_type = cond
        .get("type")
        .and_then(|v| v.as_str())
        .context("missing 'match_condition.type'")?;
    let cond_text = cond
        .get("text")
        .and_then(|v| v.as_str())
        .context("missing 'match_condition.text'")?;
    let color_str = args
        .get("color")
        .and_then(|v| v.as_str())
        .context("missing 'color'")?;

    let condition = match cond_type {
        "step_contains" => crate::mindmap::MatchCondition::StepContains(cond_text.into()),
        other => anyhow::bail!("unknown match condition type: {other}"),
    };

    let color = crate::mindmap::parse_color(color_str)
        .ok_or_else(|| anyhow::anyhow!("unknown color: {color_str}"))?;

    let rule = crate::mindmap::HighlightRule { condition, color };
    app.apply_mindmap_highlights(vec![rule]);

    Ok(format!(
        "Highlighted MindMap nodes matching 'step_contains={}' in {}",
        cond_text, color_str
    ))
}

fn execute_apply_mindmap_filter(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let filter_type = args
        .get("filter_type")
        .and_then(|v| v.as_str())
        .context("missing 'filter_type'")?;

    match filter_type {
        "clear" => {
            app.clear_mindmap_filter();
            app.clear_mindmap_highlights();
            Ok("Cleared MindMap filter and highlights".into())
        }
        "name_contains" => {
            let value = args
                .get("value")
                .and_then(|v| v.as_str())
                .context("missing 'value' for 'name_contains' filter")?;
            let filter = crate::mindmap::MindMapFilter::NameContains(value.into());
            app.apply_mindmap_filter(filter);
            Ok(format!("Applied MindMap filter: name_contains='{}'", value))
        }
        other => anyhow::bail!("unknown filter_type: {other}"),
    }
}

/// Describes the workspace owning the calling agent's directory.
///
/// Each agent runs with one member as its cwd, so this is how it learns that
/// sibling checkouts exist and where shared state lives. Teshi's feature tools
/// still act on the open project, which may be a different member.
fn execute_get_workspace_info(app: &crate::app::App, agent_idx: usize) -> Result<String> {
    let dir = app.agent_dir(agent_idx);
    let root = teshi_engine::workspace::workspaces_dir(None)?;
    let registry = teshi_engine::workspace::load_registry(&root)?;
    let Some(workspace) = teshi_engine::workspace::workspace_for_path(&registry, dir) else {
        return Ok(format!(
            "{} belongs to no Teshi workspace. Use `teshi workspace new/attach` to register it.",
            dir.display()
        ));
    };
    Ok(teshi_engine::workspace::format_workspace_info(
        workspace,
        dir,
        app.find_project_dir(),
        &root,
    ))
}

fn execute_get_project_info(app: &crate::app::App) -> Result<String> {
    let project = &app.project;
    if let Some(catalog) = &app.lazy_features {
        return Ok(format!(
            "Project directory: {}\nFeature files discovered: {}\nCatalog loading: {}\nAST/MindMap scope: current Feature only\nActive file: {}\nFiles (first 100):\n{}",
            project.root_dir.display(),
            catalog.paths.len(),
            catalog.is_loading(),
            app.file_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "none selected".into()),
            catalog
                .paths
                .iter()
                .take(100)
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }

    if project.features.is_empty() {
        let current_dir = std::env::current_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "(unknown)".into());
        return Ok(format!(
            "Project directory: {current_dir}\n             Feature files: 0\n             \n             The project is empty — there are no .feature files to inspect or edit.\n             Do NOT call get_feature_content, insert_scenario, or update_step;\n             there are no files to operate on. Inform the user that the project\n             directory is empty and suggest adding a .feature file first.\n             Stop making tool calls."
        ));
    }

    let total_scenarios: usize = project.features.iter().map(|f| f.scenario_count()).sum();
    let total_steps: usize = project
        .features
        .iter()
        .map(|f| {
            f.background.as_ref().map(|bg| bg.steps.len()).unwrap_or(0)
                + f.all_scenarios()
                    .iter()
                    .map(|s| s.steps.len())
                    .sum::<usize>()
        })
        .sum();
    let total_backgrounds: usize = project
        .features
        .iter()
        .filter(|f| f.background.is_some())
        .count();

    let file_list: Vec<String> = project
        .features
        .iter()
        .map(|f| f.file_path.to_string_lossy().to_string())
        .collect();

    let active_file = app
        .file_path
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "(none)".into());

    let current_dir = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "(unknown)".into());

    Ok(format!(
        "Project directory: {current_dir}\n\
         Feature files: {}\n\
         Total scenarios: {total_scenarios}\n\
         Total steps: {total_steps}\n\
         Features with backgrounds: {total_backgrounds}\n\
         Active file: {active_file}\n\
         Files:\n{}",
        project.features.len(),
        file_list
            .iter()
            .map(|f| format!("  - {f}"))
            .collect::<Vec<_>>()
            .join("\n"),
    ))
}

fn execute_get_feature_content(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .context("missing 'file_path'")?;

    let feature_idx = app
        .find_feature_idx_for_file(file_path)
        .with_context(|| format!("feature file not found: {file_path}"))?;

    let feature = &app.project.features[feature_idx];
    let path = feature.file_path.to_string_lossy();
    let mut out = String::new();

    out.push_str(&format!("File: {path} ({} lines)\n", feature.line_count));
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
            if let Some(ref ds) = step.doc_string {
                out.push_str("    \"\"\"\n");
                for l in ds.lines() {
                    out.push_str(&format!("    {l}\n"));
                }
                out.push_str("    \"\"\"\n");
            }
            if let Some(ref dt) = step.data_table {
                for row in dt {
                    out.push_str(&format!("      | {} |\n", row.join(" | ")));
                }
            }
        }
    }
    out.push_str(&format!("\nScenarios: {}\n", feature.scenarios.len()));
    for (idx, sc) in feature.scenarios.iter().enumerate() {
        let kind = match sc.kind {
            teshi_core::gherkin::ScenarioKind::Scenario => "Scenario",
            teshi_core::gherkin::ScenarioKind::ScenarioOutline => "Scenario Outline",
        };
        out.push_str(&format!(
            "\n  [{idx}] {kind}: {} (line {})\n",
            sc.name, sc.line_number
        ));
        if !sc.tags.is_empty() {
            out.push_str(&format!("      Tags: {}\n", sc.tags.join(" ")));
        }
        for step in &sc.steps {
            out.push_str(&format!(
                "      [{:?}] {} {} (line {})\n",
                step.keyword_type, step.keyword, step.text, step.line_number
            ));
            if let Some(ref ds) = step.doc_string {
                out.push_str("        \"\"\"\n");
                for l in ds.lines() {
                    out.push_str(&format!("        {l}\n"));
                }
                out.push_str("        \"\"\"\n");
            }
            if let Some(ref dt) = step.data_table {
                for row in dt {
                    out.push_str(&format!("          | {} |\n", row.join(" | ")));
                }
            }
        }
        for (ei, ex) in sc.examples.iter().enumerate() {
            out.push_str(&format!(
                "      Examples [{ei}] (line {}):\n",
                ex.line_number
            ));
            if !ex.headers.is_empty() {
                out.push_str(&format!("        | {} |\n", ex.headers.join(" | ")));
            }
            for row in &ex.rows {
                out.push_str(&format!("        | {} |\n", row.join(" | ")));
            }
        }
    }

    if !feature.rules.is_empty() {
        out.push_str(&format!("\nRules: {}\n", feature.rules.len()));
        for rule in &feature.rules {
            out.push_str(&format!(
                "\n  Rule: {} (line {})\n",
                rule.name, rule.line_number
            ));
            if !rule.tags.is_empty() {
                out.push_str(&format!("    Tags: {}\n", rule.tags.join(" ")));
            }
            for sc in &rule.scenarios {
                let kind = match sc.kind {
                    teshi_core::gherkin::ScenarioKind::Scenario => "Scenario",
                    teshi_core::gherkin::ScenarioKind::ScenarioOutline => "Scenario Outline",
                };
                out.push_str(&format!(
                    "\n    {}: {} (line {})\n",
                    kind, sc.name, sc.line_number
                ));
                if !sc.tags.is_empty() {
                    out.push_str(&format!("      Tags: {}\n", sc.tags.join(" ")));
                }
                for step in &sc.steps {
                    out.push_str(&format!(
                        "      [{:?}] {} {} (line {})\n",
                        step.keyword_type, step.keyword, step.text, step.line_number
                    ));
                    if let Some(ref ds) = step.doc_string {
                        out.push_str("        \"\"\"\n");
                        for l in ds.lines() {
                            out.push_str(&format!("        {l}\n"));
                        }
                        out.push_str("        \"\"\"\n");
                    }
                    if let Some(ref dt) = step.data_table {
                        for row in dt {
                            out.push_str(&format!("          | {} |\n", row.join(" | ")));
                        }
                    }
                }
            }
        }
    }

    Ok(out)
}

fn ensure_feature_writing_allowed(app: &crate::app::App, tool_name: &str) -> Result<()> {
    use teshi_agent::pipeline::GenerationStage;

    if matches!(app.generation_stage, GenerationStage::Gathering) {
        anyhow::bail!(
            "{tool_name} is blocked until requirements gathering finishes (current stage: {})",
            app.generation_stage.label()
        );
    }
    Ok(())
}

struct ExamplesTableInput {
    tags: Vec<String>,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
}

fn parse_string_array(value: &serde_json::Value, field: &str) -> Result<Vec<String>> {
    let arr = value
        .as_array()
        .with_context(|| format!("'{field}' must be an array of strings"))?;
    arr.iter()
        .enumerate()
        .map(|(idx, item)| {
            item.as_str()
                .map(String::from)
                .with_context(|| format!("'{field}[{idx}]' must be a string"))
        })
        .collect()
}

fn parse_string_matrix(value: &serde_json::Value, field: &str) -> Result<Vec<Vec<String>>> {
    let rows = value
        .as_array()
        .with_context(|| format!("'{field}' must be an array of row arrays"))?;
    rows.iter()
        .enumerate()
        .map(|(row_idx, row)| parse_string_array(row, &format!("{field}[{row_idx}]")))
        .collect()
}

fn validate_examples_cell(cell: &str, location: &str) -> Result<()> {
    if cell.contains(['|', '\n', '\r']) {
        anyhow::bail!("{location} must not contain '|', newline, or carriage return");
    }
    Ok(())
}

fn sanitize_examples_cell(cell: &str) -> String {
    cell.replace("\r\n", "\\n")
        .replace(['\r', '\n'], "\\n")
        .replace('|', "\\|")
}

fn parse_insert_examples(args: &serde_json::Value) -> Result<(bool, Vec<ExamplesTableInput>)> {
    let is_outline_arg = match args.get("is_outline") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => Some(v.as_bool().context("'is_outline' must be a boolean")?),
    };

    let examples_val = args.get("examples").filter(|v| !v.is_null());
    let headers_val = args.get("examples_headers").filter(|v| !v.is_null());
    let rows_val = args.get("examples_rows").filter(|v| !v.is_null());

    if examples_val.is_some() && (headers_val.is_some() || rows_val.is_some()) {
        anyhow::bail!("provide either 'examples' or 'examples_headers'/'examples_rows', not both");
    }

    let mut tables = Vec::new();
    if let Some(val) = examples_val {
        let arr = val
            .as_array()
            .context("'examples' must be an array of table objects")?;
        for (idx, item) in arr.iter().enumerate() {
            let obj = item
                .as_object()
                .with_context(|| format!("'examples[{idx}]' must be an object"))?;
            let tags = match obj.get("tags").filter(|v| !v.is_null()) {
                Some(v) => parse_string_array(v, &format!("examples[{idx}].tags"))?,
                None => Vec::new(),
            };
            let headers = obj
                .get("headers")
                .with_context(|| format!("missing 'examples[{idx}].headers'"))
                .and_then(|v| parse_string_array(v, &format!("examples[{idx}].headers")))?;
            let rows = match obj.get("rows").filter(|v| !v.is_null()) {
                Some(v) => parse_string_matrix(v, &format!("examples[{idx}].rows"))?,
                None => Vec::new(),
            };
            tables.push(ExamplesTableInput {
                tags,
                headers,
                rows,
            });
        }
    } else if headers_val.is_some() || rows_val.is_some() {
        let headers = headers_val
            .context("'examples_headers' is required when 'examples_rows' is provided")
            .and_then(|v| parse_string_array(v, "examples_headers"))?;
        let rows = match rows_val {
            Some(v) => parse_string_matrix(v, "examples_rows")?,
            None => Vec::new(),
        };
        tables.push(ExamplesTableInput {
            tags: Vec::new(),
            headers,
            rows,
        });
    }

    for (idx, table) in tables.iter().enumerate() {
        if table.headers.is_empty() {
            anyhow::bail!("Examples table {} requires non-empty headers", idx + 1);
        }
        for (col_idx, header) in table.headers.iter().enumerate() {
            validate_examples_cell(
                header,
                &format!("Examples table {} header {}", idx + 1, col_idx + 1),
            )?;
        }
        for (row_idx, row) in table.rows.iter().enumerate() {
            if row.len() != table.headers.len() {
                anyhow::bail!(
                    "Examples table {} row {} has {} cell(s), expected {} to match headers",
                    idx + 1,
                    row_idx + 1,
                    row.len(),
                    table.headers.len()
                );
            }
            for (col_idx, cell) in row.iter().enumerate() {
                validate_examples_cell(
                    cell,
                    &format!(
                        "Examples table {} row {} cell {}",
                        idx + 1,
                        row_idx + 1,
                        col_idx + 1
                    ),
                )?;
            }
        }
    }

    let has_examples = !tables.is_empty();
    if is_outline_arg == Some(false) && has_examples {
        anyhow::bail!("cannot provide Examples when 'is_outline' is false");
    }
    let is_outline = is_outline_arg.unwrap_or(has_examples);
    Ok((is_outline, tables))
}

fn format_examples_table(headers: &[String], rows: &[Vec<String>]) -> Vec<String> {
    let headers: Vec<String> = headers.iter().map(|h| sanitize_examples_cell(h)).collect();
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|c| sanitize_examples_cell(c)).collect())
        .collect();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.width()).collect();
    for row in &rows {
        for (idx, cell) in row.iter().enumerate() {
            if let Some(w) = widths.get_mut(idx) {
                *w = (*w).max(cell.width());
            }
        }
    }
    let format_row = |cells: &[String]| -> String {
        let mut line = String::from("|");
        for (idx, cell) in cells.iter().enumerate() {
            let pad = widths
                .get(idx)
                .copied()
                .unwrap_or(0)
                .saturating_sub(cell.width());
            line.push(' ');
            line.push_str(cell);
            for _ in 0..pad {
                line.push(' ');
            }
            line.push_str(" |");
        }
        line
    };
    let mut out = Vec::with_capacity(1 + rows.len());
    out.push(format_row(&headers));
    for row in &rows {
        out.push(format_row(row));
    }
    out
}

fn execute_insert_scenario(
    app: &mut crate::app::App,
    args_json: &str,
    tool_call_id: &str,
    agent_idx: usize,
) -> Result<String> {
    ensure_feature_writing_allowed(app, "insert_scenario")?;

    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(|v| v.as_str())
        .context("missing 'scenario_name'")?;
    let steps: Vec<String> = args
        .get("steps")
        .and_then(|v| v.as_array())
        .context("missing 'steps'")?
        .iter()
        .map(|v| v.as_str().unwrap_or("").to_string())
        .collect();
    if steps.is_empty() {
        anyhow::bail!("at least one step is required");
    }
    let (is_outline, examples) = parse_insert_examples(&args)?;
    let insert_after_line: Option<usize> = args
        .get("insert_after_line")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    let tags: Vec<String> = args
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let test_point_ids: Vec<String> = args
        .get("test_point_ids")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    validate_insert_scenario_traceability(app, file_path, scenario_name, &test_point_ids)?;
    let tags = teshi_core::authoring::merge_scenario_tags(&tags, &test_point_ids);

    // Determine insertion line: use provided value, or default to end of file
    let line = insert_after_line.unwrap_or_else(|| app.line_count_for_file(file_path).unwrap_or(0));

    // Verify the file exists in the project and get index
    let feature_idx = app.find_feature_idx_for_file(file_path).with_context(|| {
        let available: Vec<String> = app
            .project
            .features
            .iter()
            .map(|f| f.file_path.to_string_lossy().to_string())
            .collect();
        format!(
            "Feature file '{}' not found in project. Available files: {}",
            file_path,
            if available.is_empty() {
                "(none)".into()
            } else {
                available.join(", ")
            }
        )
    })?;

    let old_buffer_snapshot = app
        .buffers
        .get(feature_idx)
        .map_or(String::new(), |b| b.as_string());
    let lang_code = GherkinLanguages::detect_from_content(&old_buffer_snapshot);
    let lang = GherkinLanguages::global().get(lang_code);
    let scenario_kw = if is_outline {
        lang.primary_structural(StructuralType::ScenarioOutline)
    } else {
        lang.primary_structural(StructuralType::Scenario)
    };
    let examples_kw = lang.primary_structural(StructuralType::Examples);

    // Build the Gherkin text block
    let mut text_block = String::new();
    // Leading blank line for separation
    text_block.push('\n');
    // Tags (including @teshi-tp:<id> for traceability)
    if !tags.is_empty() {
        text_block.push_str("  ");
        text_block.push_str(&tags.join(" "));
        text_block.push('\n');
    }
    // Scenario / Scenario Outline header
    text_block.push_str(&format!("  {scenario_kw} {scenario_name}\n"));
    // Steps
    for step in &steps {
        text_block.push_str(&format!("    {step}\n"));
    }
    // Examples tables
    for table in &examples {
        text_block.push('\n');
        if !table.tags.is_empty() {
            text_block.push_str("    ");
            text_block.push_str(&table.tags.join(" "));
            text_block.push('\n');
        }
        text_block.push_str(&format!("    {examples_kw}\n"));
        for row_line in format_examples_table(&table.headers, &table.rows) {
            text_block.push_str(&format!("      {row_line}\n"));
        }
    }

    let change = AgentPendingChange {
        description: format!("insert scenario \"{scenario_name}\" in {file_path}"),
        file_path: file_path.to_string(),
        mutation: AgentMutation::InsertAfterLine {
            after_line_1based: line,
            text: text_block.clone(),
        },
        scenario_name: scenario_name.to_string(),
        test_point_ids,
        tool_call_id: tool_call_id.to_string(),
        old_buffer_snapshot,
        agent_idx,
    };

    app.queue_agent_change(change);

    Ok(format!(
        "Scenario \"{scenario_name}\" queued for insertion in {file_path} at line {line}. Awaiting user confirmation."
    ))
}

pub(crate) fn validate_insert_scenario_traceability(
    app: &crate::app::App,
    file_path: &str,
    scenario_name: &str,
    test_point_ids: &[String],
) -> Result<()> {
    let unique_ids: HashSet<&str> = test_point_ids.iter().map(String::as_str).collect();
    if unique_ids.len() != test_point_ids.len() {
        anyhow::bail!("insert_scenario test_point_ids must not contain duplicates");
    }

    if let Some(plan) = app.pipeline_plan.as_ref() {
        let requested_path = std::path::Path::new(file_path);
        let relative_path = requested_path
            .strip_prefix(&app.project.root_dir)
            .unwrap_or(requested_path)
            .to_string_lossy()
            .replace('\\', "/");
        let relative_path = relative_path.strip_prefix("./").unwrap_or(&relative_path);
        let feature = plan
            .features
            .iter()
            .find(|feature| feature.file_name.replace('\\', "/") == relative_path)
            .with_context(|| {
                format!("insert_scenario file '{file_path}' is not in the accepted plan")
            })?;
        let scenario = feature
            .scenarios
            .iter()
            .find(|scenario| scenario.name == scenario_name)
            .with_context(|| {
                format!(
                    "insert_scenario scenario '{scenario_name}' is not planned for '{}'",
                    feature.file_name
                )
            })?;
        let planned_ids: HashSet<&str> =
            scenario.test_point_ids.iter().map(String::as_str).collect();
        if unique_ids != planned_ids {
            anyhow::bail!(
                "insert_scenario test_point_ids for '{}' must exactly match the accepted plan",
                scenario_name
            );
        }
    }

    let test_points = app
        .authoring_ui
        .artifacts
        .as_ref()
        .map(|artifacts| artifacts.test_points.test_points.as_slice())
        .unwrap_or(&[]);
    for id in test_point_ids {
        let test_point = test_points
            .iter()
            .find(|test_point| test_point.id == *id)
            .with_context(|| format!("insert_scenario references unknown test point '{id}'"))?;
        if test_point.review_state == teshi_core::authoring::ReviewState::Rejected {
            anyhow::bail!("insert_scenario test point '{id}' is Rejected");
        }
    }
    Ok(())
}

fn execute_update_step(
    app: &mut crate::app::App,
    args_json: &str,
    tool_call_id: &str,
    agent_idx: usize,
) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(|v| v.as_str())
        .context("missing 'scenario_name'")?;
    let step_index: usize = args
        .get("step_index")
        .and_then(|v| v.as_u64())
        .context("missing 'step_index'")? as usize;
    let new_text = args
        .get("new_text")
        .and_then(|v| v.as_str())
        .context("missing 'new_text'")?;

    // Find the feature file
    let feature_idx = app
        .find_feature_idx_for_file(file_path)
        .with_context(|| format!("feature file not found: {file_path}"))?;

    // Find the scenario by name in the parsed AST
    let scenario = app.project.features[feature_idx]
        .scenarios
        .iter()
        .find(|s| s.name == scenario_name)
        .with_context(|| format!("scenario \"{scenario_name}\" not found in {file_path}"))?;

    // Verify step index is in bounds
    if step_index >= scenario.steps.len() {
        let count = scenario.steps.len();
        anyhow::bail!(
            "step_index {step_index} is out of bounds. Scenario \"{scenario_name}\" has {count} step(s) (valid indices: 0..{})",
            if count == 0 { 0 } else { count - 1 }
        );
    }

    let step = &scenario.steps[step_index];
    let row_0based = step.line_number.saturating_sub(1);

    // Read the current line from the buffer
    let old_line = app.buffers[feature_idx].line(row_0based);

    // Reconstruct the line: preserve indentation and keyword, replace the body text
    let trimmed = old_line.trim_start();
    let leading_len = old_line.len().saturating_sub(trimmed.len());
    let leading_ws = &old_line[..leading_len];
    let new_line = format!("{leading_ws}{} {}", step.keyword, new_text);

    let short_desc = if scenario_name.len() > 30 {
        format!("{}...", &scenario_name[..27])
    } else {
        scenario_name.to_string()
    };

    let change = AgentPendingChange {
        description: format!(
            "update step {} in scenario \"{short_desc}\" in {file_path}",
            step_index
        ),
        file_path: file_path.to_string(),
        mutation: AgentMutation::ReplaceLine {
            row_0based,
            new_text: new_line,
        },
        scenario_name: scenario_name.to_string(),
        test_point_ids: Vec::new(),
        tool_call_id: tool_call_id.to_string(),
        old_buffer_snapshot: app
            .buffers
            .get(feature_idx)
            .map_or(String::new(), |b| b.as_string()),
        agent_idx,
    };

    app.queue_agent_change(change);

    Ok(format!(
        "Step {step_index} in scenario \"{scenario_name}\" queued for update. New text will be: \"{}\"",
        new_text
    ))
}

// ── create_feature_file ──────────────────────────────────────────────────────

fn normalize_relative_feature_path(path: &std::path::Path, root_dir: &std::path::Path) -> String {
    let rel = path.strip_prefix(root_dir).unwrap_or(path);
    let text = rel.to_string_lossy().replace('\\', "/");
    text.strip_prefix("./").unwrap_or(&text).to_string()
}

fn infer_language_from_path(file_name: &str) -> Option<String> {
    let langs = GherkinLanguages::global();
    let path = std::path::Path::new(file_name);
    let parent_components: Vec<_> = path
        .parent()
        .into_iter()
        .flat_map(|p| p.components())
        .filter_map(|c| c.as_os_str().to_str())
        .collect();
    for segment in parent_components.into_iter().rev() {
        let normalized = segment.replace('_', "-");
        if normalized.eq_ignore_ascii_case("en-US") || normalized.eq_ignore_ascii_case("en-GB") {
            return Some("en".to_string());
        }
        // Only treat multi-subtag locale directories (e.g. `zh-CN`, `zh-TW`) as path hints
        // to avoid false positives from 2-letter folder names like `it/`, `id/`, or `no/`.
        if normalized.contains('-')
            && let Some(lang) = langs.resolve(&normalized)
        {
            return Some(lang.code.clone());
        }
    }
    None
}

fn infer_unanimous_language<'a, I>(languages: I) -> Option<String>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut detected: Option<&str> = None;
    for lang in languages {
        let trimmed = lang.trim();
        if trimmed.is_empty() {
            continue;
        }
        match detected {
            None => detected = Some(trimmed),
            Some(prev) if prev == trimmed => {}
            Some(_) => return None,
        }
    }
    detected.map(String::from)
}

fn infer_sibling_feature_language(
    app: &crate::app::App,
    full_path: &std::path::Path,
) -> Option<String> {
    let target_dir = full_path.parent()?;
    let target_dir_norm = normalize_relative_feature_path(target_dir, &app.project.root_dir);
    let same_dir_langs: Vec<&str> = app
        .project
        .features
        .iter()
        .filter(|f| {
            f.file_path.parent().is_some_and(|p| {
                normalize_relative_feature_path(p, &app.project.root_dir) == target_dir_norm
            })
        })
        .map(|f| f.language.as_str())
        .collect();
    if let Some(lang) = infer_unanimous_language(same_dir_langs) {
        return Some(lang);
    }

    if let Some(catalog) = &app.lazy_features {
        let mut sibling_langs = Vec::new();
        for path in &catalog.paths {
            let matches_dir = path.parent().is_some_and(|p| {
                normalize_relative_feature_path(p, &app.project.root_dir) == target_dir_norm
            });
            if matches_dir && let Ok(content) = std::fs::read_to_string(path) {
                sibling_langs.push(GherkinLanguages::detect_from_content(&content).to_string());
                if sibling_langs.len() >= 8 {
                    break;
                }
            }
        }
        if let Some(lang) = infer_unanimous_language(sibling_langs.iter().map(String::as_str)) {
            return Some(lang);
        }
    }
    None
}

fn resolve_create_feature_language(
    app: &crate::app::App,
    file_name: &str,
    explicit_language: Option<&str>,
    background_steps: &[String],
) -> Result<String> {
    let langs = GherkinLanguages::global();
    if let Some(raw) = explicit_language.map(str::trim).filter(|s| !s.is_empty()) {
        let lang = langs.resolve(raw).with_context(|| {
            format!("unsupported Gherkin language '{raw}' (examples: 'en', 'zh-CN', 'zh-TW', 'ja', 'fr')")
        })?;
        return Ok(lang.code.clone());
    }

    let rel_target =
        normalize_relative_feature_path(std::path::Path::new(file_name), &app.project.root_dir);
    if let Some(plan) = app.pipeline_plan.as_ref()
        && let Some(planned) = plan.features.iter().find(|f| {
            normalize_relative_feature_path(
                std::path::Path::new(&f.file_name),
                &app.project.root_dir,
            ) == rel_target
        })
        && let Some(raw) = planned
            .language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let lang = langs.resolve(raw).with_context(|| {
            format!("unsupported Gherkin language '{raw}' in plan for '{file_name}'")
        })?;
        return Ok(lang.code.clone());
    }

    let full_path = app.project.root_dir.join(file_name);
    let sibling_lang = infer_sibling_feature_language(app, &full_path);
    let path_lang = infer_language_from_path(file_name);
    let project_lang =
        infer_unanimous_language(app.project.features.iter().map(|f| f.language.as_str()));

    if !background_steps.is_empty() {
        let mut preferred: Vec<String> = Vec::new();
        for candidate in [&sibling_lang, &path_lang, &project_lang] {
            if let Some(code) = candidate
                && !preferred.contains(code)
            {
                preferred.push(code.clone());
            }
        }
        let pref_refs: Vec<&str> = preferred.iter().map(String::as_str).collect();
        if let Some(lang) = langs.infer_from_steps(background_steps, &pref_refs) {
            return Ok(lang.code.clone());
        }
    }

    if let Some(code) = sibling_lang.or(path_lang).or(project_lang)
        && let Some(lang) = langs.resolve(&code)
    {
        return Ok(lang.code.clone());
    }

    Ok("en".to_string())
}

/// Validates that `file_name` is a safe relative `.feature` path staying inside
/// `root_dir`, rejecting absolute paths, traversal segments, empty stems (such
/// as `.feature`), and symlink escapes through existing ancestor directories.
pub(crate) fn validate_relative_feature_path(
    root_dir: &std::path::Path,
    file_name: &str,
) -> Result<std::path::PathBuf> {
    if file_name.is_empty() || file_name.contains('\0') {
        anyhow::bail!("file_name cannot be empty or contain NUL characters");
    }
    if !file_name.ends_with(".feature") {
        anyhow::bail!("file_name must end with '.feature', got: {file_name}");
    }
    if file_name.starts_with('/') || file_name.starts_with('\\') {
        anyhow::bail!(
            "file_name must be a relative path inside the project root, got: {file_name}"
        );
    }
    let candidate = std::path::Path::new(file_name);
    if candidate.is_absolute() {
        anyhow::bail!(
            "file_name must be a relative path inside the project root, got: {file_name}"
        );
    }
    let mut clean_rel = std::path::PathBuf::new();
    let mut last_segment: Option<&std::ffi::OsStr> = None;
    for component in candidate.components() {
        match component {
            std::path::Component::Normal(part) => {
                if part.to_string_lossy().contains('\\') {
                    anyhow::bail!(
                        "file_name must use '/' separators without backslashes, got: {file_name}"
                    );
                }
                clean_rel.push(part);
                last_segment = Some(part);
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                anyhow::bail!(
                    "file_name must be a relative path inside the project root without '..': {file_name}"
                );
            }
        }
    }
    let Some(last_name) = last_segment.and_then(|s| s.to_str()) else {
        anyhow::bail!("file_name must include a valid filename, got: {file_name}");
    };
    let stem = last_name.strip_suffix(".feature").unwrap_or("");
    if stem.trim().is_empty() {
        anyhow::bail!("file_name must have a non-empty name before '.feature', got: {file_name}");
    }

    let full_path = root_dir.join(&clean_rel);
    if let Ok(canonical_root) = std::fs::canonicalize(root_dir) {
        if std::fs::symlink_metadata(&full_path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            anyhow::bail!(
                "refusing to write through symlink path: {}",
                full_path.display()
            );
        }
        for ancestor in full_path.ancestors() {
            if let Ok(canonical_ancestor) = std::fs::canonicalize(ancestor) {
                if !canonical_ancestor.starts_with(&canonical_root) {
                    anyhow::bail!("file_name resolves outside the project root: {file_name}");
                }
                break;
            }
            if std::fs::symlink_metadata(ancestor).is_ok_and(|meta| meta.file_type().is_symlink()) {
                anyhow::bail!("file_name traverses a broken or disallowed symlink: {file_name}");
            }
        }
    }

    Ok(full_path)
}

fn execute_create_feature_file(
    app: &mut crate::app::App,
    args_json: &str,
    tool_call_id: &str,
    agent_idx: usize,
) -> Result<String> {
    ensure_feature_writing_allowed(app, "create_feature_file")?;

    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let file_name = args
        .get("file_name")
        .and_then(|v| v.as_str())
        .context("missing 'file_name'")?;
    let feature_name = args
        .get("feature_name")
        .and_then(|v| v.as_str())
        .context("missing 'feature_name'")?;
    let explicit_language = match args.get("language") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => Some(v.as_str().context("'language' must be a string")?),
    };
    let description: Vec<String> = args
        .get("description")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let tags: Vec<String> = args
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let background_steps: Vec<String> = args
        .get("background_steps")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    // Validate relative path and check for collision
    let full_path = validate_relative_feature_path(&app.project.root_dir, file_name)?;
    if full_path.exists() || std::fs::symlink_metadata(&full_path).is_ok() {
        anyhow::bail!("file already exists: {}", full_path.display());
    }

    let lang_code =
        resolve_create_feature_language(app, file_name, explicit_language, &background_steps)?;
    let lang = GherkinLanguages::global().get(&lang_code);
    let feature_kw = lang.primary_structural(StructuralType::Feature);
    let background_kw = lang.primary_structural(StructuralType::Background);

    // Build Gherkin content
    let mut content = String::new();
    content.push_str(&format!("# language: {}\n\n", lang.code));
    if !tags.is_empty() {
        content.push_str(&tags.join(" "));
        content.push('\n');
    }
    content.push_str(&format!("{feature_kw} {feature_name}\n"));
    if !description.is_empty() {
        for line in &description {
            content.push_str(&format!("  {line}\n"));
        }
    }
    if !background_steps.is_empty() {
        content.push_str(&format!("\n  {background_kw}\n"));
        for step in &background_steps {
            content.push_str(&format!("    {step}\n"));
        }
    }

    let change = AgentPendingChange {
        description: format!("create feature file \"{file_name}\""),
        file_path: file_name.to_string(),
        mutation: AgentMutation::CreateFile {
            file_name: file_name.to_string(),
            text: content.clone(),
        },
        scenario_name: feature_name.to_string(),
        test_point_ids: Vec::new(),
        tool_call_id: tool_call_id.to_string(),
        old_buffer_snapshot: String::new(),
        agent_idx,
    };

    app.queue_agent_change(change);

    Ok(format!(
        "Feature file \"{file_name}\" queued for creation. Awaiting user confirmation."
    ))
}

// ── delete_scenario ──────────────────────────────────────────────────────────

fn execute_delete_scenario(
    app: &mut crate::app::App,
    args_json: &str,
    tool_call_id: &str,
    agent_idx: usize,
) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(|v| v.as_str())
        .context("missing 'scenario_name'")?;

    let feature_idx = app
        .find_feature_idx_for_file(file_path)
        .with_context(|| format!("feature file not found: {file_path}"))?;

    let feature = &app.project.features[feature_idx];
    let scenario = feature
        .scenarios
        .iter()
        .find(|s| s.name == scenario_name)
        .with_context(|| format!("scenario \"{scenario_name}\" not found in {file_path}"))?;

    let start_row = scenario.line_number.saturating_sub(1);

    // Determine end row: scan buffer forward from start_row until we hit
    // the next scenario header or EOF
    let buffer_content = app.buffers[feature_idx].as_string();
    let lines: Vec<&str> = buffer_content.lines().collect();
    let mut end_row = lines.len();
    for (i, line) in lines.iter().enumerate().skip(start_row + 1) {
        let trimmed = line.trim_start();
        let lang = app.buffers[feature_idx].language();
        if lang
            .match_structural_prefix(trimmed)
            .is_some_and(|(_, st)| {
                matches!(
                    st,
                    StructuralType::Scenario | StructuralType::ScenarioOutline
                )
            })
        {
            end_row = i;
            break;
        }
        if lang
            .match_structural_prefix(trimmed)
            .is_some_and(|(_, st)| st == StructuralType::Examples)
        {
            // Let it pass — still part of the current scenario outline
            continue;
        }
        if trimmed.starts_with('|') {
            // Table row — part of Examples
            continue;
        }
    }

    let short_desc = if scenario_name.len() > 30 {
        format!("{}...", &scenario_name[..27])
    } else {
        scenario_name.to_string()
    };

    let change = AgentPendingChange {
        description: format!("delete scenario \"{short_desc}\" from {file_path}"),
        file_path: file_path.to_string(),
        mutation: AgentMutation::DeleteRange {
            start_row_0based: start_row,
            end_row_0based: end_row,
        },
        scenario_name: scenario_name.to_string(),
        test_point_ids: Vec::new(),
        tool_call_id: tool_call_id.to_string(),
        old_buffer_snapshot: app.buffers[feature_idx].as_string(),
        agent_idx,
    };

    app.queue_agent_change(change);

    Ok(format!(
        "Scenario \"{scenario_name}\" queued for deletion from {file_path}. Awaiting user confirmation."
    ))
}

// ── rename_scenario ──────────────────────────────────────────────────────────

fn execute_rename_scenario(
    app: &mut crate::app::App,
    args_json: &str,
    tool_call_id: &str,
    agent_idx: usize,
) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(|v| v.as_str())
        .context("missing 'scenario_name'")?;
    let new_name = args
        .get("new_name")
        .and_then(|v| v.as_str())
        .context("missing 'new_name'")?;

    let feature_idx = app
        .find_feature_idx_for_file(file_path)
        .with_context(|| format!("feature file not found: {file_path}"))?;

    let feature = &app.project.features[feature_idx];
    let scenario = feature
        .scenarios
        .iter()
        .find(|s| s.name == scenario_name)
        .with_context(|| format!("scenario \"{scenario_name}\" not found in {file_path}"))?;

    let row_0based = scenario.line_number.saturating_sub(1);
    let old_buffer_snapshot = app.buffers[feature_idx].as_string();
    let lang_code = GherkinLanguages::detect_from_content(&old_buffer_snapshot);
    let lang = GherkinLanguages::global().get(lang_code);
    let old_line = app.buffers[feature_idx].line(row_0based);
    let trimmed = old_line.trim_start();
    let leading_len = old_line.len().saturating_sub(trimmed.len());
    let leading_ws = &old_line[..leading_len];
    let keyword = lang
        .match_structural_prefix(trimmed)
        .map(|(kw, _)| kw)
        .unwrap_or_else(|| match scenario.kind {
            teshi_core::gherkin::ScenarioKind::Scenario => {
                lang.primary_structural(StructuralType::Scenario)
            }
            teshi_core::gherkin::ScenarioKind::ScenarioOutline => {
                lang.primary_structural(StructuralType::ScenarioOutline)
            }
        });
    let new_line = format!("{leading_ws}{keyword} {new_name}");

    let change = AgentPendingChange {
        description: format!(
            "rename scenario \"{scenario_name}\" to \"{new_name}\" in {file_path}"
        ),
        file_path: file_path.to_string(),
        mutation: AgentMutation::ReplaceLine {
            row_0based,
            new_text: new_line,
        },
        scenario_name: new_name.to_string(),
        test_point_ids: Vec::new(),
        tool_call_id: tool_call_id.to_string(),
        old_buffer_snapshot,
        agent_idx,
    };

    app.queue_agent_change(change);

    Ok(format!(
        "Scenario \"{scenario_name}\" queued for rename to \"{new_name}\" in {file_path}. Awaiting user confirmation."
    ))
}

// ── reorder_steps ────────────────────────────────────────────────────────────

fn execute_reorder_steps(
    app: &mut crate::app::App,
    args_json: &str,
    tool_call_id: &str,
    agent_idx: usize,
) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .context("missing 'file_path'")?;
    let scenario_name = args
        .get("scenario_name")
        .and_then(|v| v.as_str())
        .context("missing 'scenario_name'")?;
    let step_order: Vec<usize> = args
        .get("step_order")
        .and_then(|v| v.as_array())
        .context("missing 'step_order'")?
        .iter()
        .map(|v| {
            v.as_u64()
                .map(|n| n as usize)
                .context("step_order must be integers")
        })
        .collect::<Result<Vec<_>>>()?;

    let feature_idx = app
        .find_feature_idx_for_file(file_path)
        .with_context(|| format!("feature file not found: {file_path}"))?;

    let feature = &app.project.features[feature_idx];
    let scenario = feature
        .scenarios
        .iter()
        .find(|s| s.name == scenario_name)
        .with_context(|| format!("scenario \"{scenario_name}\" not found in {file_path}"))?;

    let n = scenario.steps.len();
    if step_order.len() != n {
        anyhow::bail!(
            "step_order must be a permutation of 0..{n} (got {} values)",
            step_order.len()
        );
    }
    let mut seen = vec![false; n];
    for &idx in &step_order {
        if idx >= n {
            anyhow::bail!("step index {idx} out of bounds (scenario has {n} steps)");
        }
        seen[idx] = true;
    }
    for (i, &was_seen) in seen.iter().enumerate() {
        if !was_seen {
            anyhow::bail!("step_order is missing index {i} (must be a permutation)");
        }
    }

    // Build new step lines in the new order
    let mut new_step_lines: Vec<String> = Vec::new();
    for &idx in &step_order {
        let step = &scenario.steps[idx];
        let row_0based = step.line_number.saturating_sub(1);
        let old_line = app.buffers[feature_idx].line(row_0based);
        new_step_lines.push(old_line.to_string());
    }

    let start_row = scenario.steps[0].line_number.saturating_sub(1);
    let last_step = &scenario.steps[n - 1];
    let end_row = last_step.line_number; // exclusive (1-based → 0-based + 1)

    let new_text = new_step_lines.join("\n");

    let short_desc = if scenario_name.len() > 30 {
        format!("{}...", &scenario_name[..27])
    } else {
        scenario_name.to_string()
    };

    let change = AgentPendingChange {
        description: format!("reorder steps in scenario \"{short_desc}\" in {file_path}"),
        file_path: file_path.to_string(),
        mutation: AgentMutation::ReplaceRange {
            start_row_0based: start_row,
            end_row_0based: end_row,
            new_text,
        },
        scenario_name: scenario_name.to_string(),
        test_point_ids: Vec::new(),
        tool_call_id: tool_call_id.to_string(),
        old_buffer_snapshot: app.buffers[feature_idx].as_string(),
        agent_idx,
    };

    app.queue_agent_change(change);

    Ok(format!(
        "Steps in scenario \"{scenario_name}\" queued for reordering. Awaiting user confirmation."
    ))
}

// ── search_features ──────────────────────────────────────────────────────────

fn execute_search_features(app: &crate::app::App, args_json: &str) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let tag_filter = args.get("tag").and_then(|v| v.as_str());
    let step_contains = args.get("step_contains").and_then(|v| v.as_str());
    let name_contains = args.get("scenario_name_contains").and_then(|v| v.as_str());

    if tag_filter.is_none() && step_contains.is_none() && name_contains.is_none() {
        anyhow::bail!(
            "at least one filter (tag, step_contains, or scenario_name_contains) must be provided"
        );
    }

    let mut results: Vec<String> = Vec::new();

    for feature in app.feature_scope(None) {
        let feature = feature?;
        let file_path = feature.file_path.to_string_lossy();
        for scenario in feature.all_scenarios() {
            // Check tag filter
            if let Some(tag) = tag_filter
                && !scenario.tags.iter().any(|t| t == tag)
            {
                continue;
            }
            // Check name contains filter
            if let Some(nc) = name_contains
                && !scenario.name.to_lowercase().contains(&nc.to_lowercase())
            {
                continue;
            }
            // Check step contains filter
            if let Some(sc) = step_contains {
                let step_matches = scenario
                    .steps
                    .iter()
                    .any(|s| s.text.to_lowercase().contains(&sc.to_lowercase()));
                if !step_matches {
                    continue;
                }
            }

            results.push(format!(
                "{}:{} | Scenario: {} | {} step(s)",
                file_path,
                scenario.line_number,
                scenario.name,
                scenario.steps.len()
            ));
        }
    }

    if results.is_empty() {
        Ok("No scenarios matched the given filters.".to_string())
    } else {
        Ok(format!(
            "Found {} matching scenario(s):\n{}",
            results.len(),
            results.join("\n")
        ))
    }
}

// ── run_tests ────────────────────────────────────────────────────────────────

fn execute_run_tests(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    use std::time::Duration;

    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let feature_path_filter = args.get("feature_path").and_then(|v| v.as_str());
    let scenario_name_filter = args.get("scenario_name").and_then(|v| v.as_str());

    // Build run cases from project features
    let mut cases: Vec<crate::runner::RunCase> = Vec::new();
    for feature in app.feature_scope(feature_path_filter) {
        let feature = feature?;
        let fp = feature.file_path.to_string_lossy().to_string();
        for scenario in feature.all_scenarios() {
            if let Some(filter_name) = scenario_name_filter
                && scenario.name != filter_name
            {
                continue;
            }
            cases.push(crate::runner::RunCase {
                id: format!("{}:{}", feature.file_path.to_string_lossy(), scenario.name),
                feature_path: fp.clone(),
                scenario: scenario.name.clone(),
                line_number: Some(scenario.line_number),
                until_line: scenario.steps.last().map(|s| s.line_number),
            });
        }
    }

    if cases.is_empty() {
        anyhow::bail!("no matching scenarios found to run");
    }

    let total = cases.len();
    let (rx, _cancel) =
        crate::runner::start_routed_run(&app.project.root_dir, &app.run_routes, cases)
            .context("failed to start test run")?;

    let mut passed = 0u32;
    let mut failed = 0u32;
    let mut skipped = 0u32;
    let mut blocked = 0u32;
    let mut details: Vec<String> = Vec::new();

    loop {
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(event) => match event {
                crate::runner::RunEvent::CasePassed {
                    case_id,
                    duration_ms,
                } => {
                    passed += 1;
                    details.push(format!(
                        "  PASS  {} ({}ms)",
                        case_id,
                        duration_ms.unwrap_or(0)
                    ));
                }
                crate::runner::RunEvent::CaseFailed {
                    case_id,
                    duration_ms,
                    error,
                } => {
                    failed += 1;
                    details.push(format!(
                        "  FAIL  {} ({}ms): {}",
                        case_id,
                        duration_ms.unwrap_or(0),
                        error.message
                    ));
                }
                crate::runner::RunEvent::CaseSkipped { case_id, reason } => {
                    skipped += 1;
                    details.push(format!(
                        "  SKIP  {}: {}",
                        case_id,
                        reason.unwrap_or_else(|| "unknown".to_string())
                    ));
                }
                crate::runner::RunEvent::CaseBlocked {
                    case_id,
                    reason,
                    category,
                } => {
                    blocked += 1;
                    details.push(format!(
                        "  BLOCK {}: {}",
                        case_id,
                        crate::runner::blocked_message(reason.as_deref(), category.as_deref())
                    ));
                }
                crate::runner::RunEvent::RunnerError { message } => {
                    details.push(format!("  ERROR runner: {message}"));
                }
                _ => {}
            },
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }

    Ok(format!(
        "Test run complete: {passed} passed, {failed} failed, {skipped} skipped, {blocked} blocked out of {total} total.\n\nDetails:\n{}",
        details.join("\n")
    ))
}

// ── submit_requirements ───────────────────────────────────────────────────────

fn generation_is_paused(app: &crate::app::App) -> Result<()> {
    if let Some(reason) = &app.generation_paused_reason {
        anyhow::bail!("generation is paused: {reason}");
    }
    Ok(())
}

fn active_or_default_scope(
    app: &crate::app::App,
) -> Option<teshi_agent::pipeline::RequirementSourceScope> {
    if let Some(scope) = app.generation_scope.clone() {
        return Some(scope);
    }
    app.authoring_ui
        .artifacts
        .as_ref()
        .and_then(|artifacts| artifacts.index.store_id.clone())
        .map(|store_id| teshi_agent::pipeline::RequirementSourceScope {
            store_id,
            iteration: teshi_core::authoring::RequirementIterationFilter::All,
            project_filter: app.authoring_ui.project_filter.clone(),
        })
}

fn reload_requirement_store(app: &mut crate::app::App) -> Result<()> {
    app.authoring_ui.project_root = app.project.root_dir.clone();
    app.authoring_ui.requirements_root = app.requirements_root.clone();
    app.authoring_ui.reload_from_disk()
}

fn execute_list_requirement_documents(app: &mut crate::app::App) -> Result<String> {
    generation_is_paused(app)?;
    reload_requirement_store(app)?;
    let Some(scope) = active_or_default_scope(app) else {
        return Ok("[]".into());
    };
    let Some(artifacts) = app.authoring_ui.artifacts.as_ref() else {
        return Ok("[]".into());
    };
    let metas = teshi_agent::pipeline::documents_in_scope(&artifacts.index, &scope)
        .map_err(|err| anyhow::anyhow!(err))?;
    let payload: Vec<serde_json::Value> = metas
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

fn execute_read_requirement_document(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    generation_is_paused(app)?;
    reload_requirement_store(app)?;
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let document_id = args
        .get("document_id")
        .and_then(|v| v.as_str())
        .context("missing 'document_id'")?
        .trim()
        .to_string();
    let Some(scope) = active_or_default_scope(app) else {
        anyhow::bail!("requirement store is uninitialized");
    };
    let store_id = match args.get("store_id").and_then(|v| v.as_str()) {
        Some(raw) => teshi_core::authoring::RequirementStoreId::parse(raw)
            .map_err(|err| anyhow::anyhow!(err.to_string()))?,
        None => scope.store_id.clone(),
    };
    let artifacts = app
        .authoring_ui
        .artifacts
        .as_ref()
        .context("authoring artifacts unavailable")?;
    let document = teshi_agent::pipeline::read_document_in_scope(
        &artifacts.documents,
        &artifacts.index,
        &scope,
        &store_id,
        &document_id,
    )
    .map_err(|err| anyhow::anyhow!(err))?;
    Ok(serde_json::to_string(&serde_json::json!({
        "document_id": document.meta.id,
        "store_id": scope.store_id.to_string(),
        "revision": document.meta.revision.as_str(),
        "iteration": document.meta.iteration,
        "path": document.meta.path,
        "markdown": document.body,
    }))?)
}

fn execute_submit_requirements(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    generation_is_paused(app)?;
    reload_requirement_store(app)?;
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let feature_name = args
        .get("feature_name")
        .and_then(|v| v.as_str())
        .context("missing 'feature_name'")?
        .to_string();
    let description = args
        .get("description")
        .and_then(|v| v.as_str())
        .map(String::from);
    let scenario_descriptions: Vec<String> = args
        .get("scenario_descriptions")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let source_refs = parse_source_refs(args.get("source_refs"), app)?;
    let tags: Vec<String> = args
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let requirement = teshi_agent::pipeline::Requirement {
        feature_name,
        description,
        scenario_descriptions,
        source_refs,
        tags,
    };
    if !requirement.has_usable_sources() {
        anyhow::bail!(
            "submit_requirements requires source_refs and/or scenario_descriptions (pasted text)"
        );
    }
    if !requirement.source_refs.is_empty() && app.generation_scope.is_none() {
        app.generation_scope = active_or_default_scope(app);
    }

    app.pipeline_requirement = Some(requirement);
    // Strict proposes test points for human review; Direct (user-authorized
    // no-review) skips that persistence and goes straight to planning.
    if app.review_policy == teshi_agent::pipeline::ReviewPolicy::Direct {
        app.generation_stage = teshi_agent::pipeline::GenerationStage::Planning;
        app.persist_generation_state()?;
        return Ok(
            "Requirements collected. The active policy is Direct (no human review): call `generate_plan` directly. `test_point_ids` may be empty or omitted; do not propose test points, invent IDs, or fabricate approvals.".into(),
        );
    }
    app.generation_stage = teshi_agent::pipeline::GenerationStage::GeneratingTestPoints;
    app.persist_generation_state()?;

    Ok(
        "Requirements collected. Now call `propose_test_points` with non-Gherkin verification intents."
            .into(),
    )
}

fn parse_source_refs(
    value: Option<&serde_json::Value>,
    app: &crate::app::App,
) -> Result<Vec<teshi_agent::pipeline::RequirementSourceRef>> {
    let Some(arr) = value.and_then(|v| v.as_array()) else {
        return Ok(Vec::new());
    };
    let mut submitted = Vec::new();
    for item in arr {
        let document_id = item
            .get("document_id")
            .and_then(|v| v.as_str())
            .context("source_refs[].document_id is required")?
            .to_string();
        let store_id = match item.get("store_id").and_then(|v| v.as_str()) {
            Some(raw) => Some(
                teshi_core::authoring::RequirementStoreId::parse(raw)
                    .map_err(|err| anyhow::anyhow!(err.to_string()))?,
            ),
            None => None,
        };
        let range = if let Some(range_val) = item.get("range") {
            let start = range_val
                .get("start")
                .and_then(|v| v.as_u64())
                .context("source_refs[].range.start is required")? as u32;
            let end = range_val
                .get("end")
                .and_then(|v| v.as_u64())
                .context("source_refs[].range.end is required")? as u32;
            if start >= end {
                anyhow::bail!("source_refs[].range must be non-empty (start < end)");
            }
            Some(teshi_core::authoring::TextRange::new(start, end))
        } else {
            None
        };
        submitted.push(teshi_agent::pipeline::SubmittedSourceRef {
            store_id,
            document_id,
            range,
        });
    }
    if submitted.is_empty() {
        return Ok(Vec::new());
    }
    let scope = active_or_default_scope(app).ok_or_else(|| {
        anyhow::anyhow!("submit_requirements source_refs require an initialized requirement store")
    })?;
    let artifacts =
        app.authoring_ui.artifacts.as_ref().ok_or_else(|| {
            anyhow::anyhow!("requirement documents are unavailable for source_refs")
        })?;
    teshi_agent::pipeline::resolve_submitted_source_refs(
        &submitted,
        &scope,
        &artifacts.index,
        &artifacts.documents,
    )
    .map_err(|err| anyhow::anyhow!(err))
}

// ── propose_test_points ───────────────────────────────────────────────────────

fn execute_propose_test_points(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    // Direct (no-review) generation must not persist test points or create an
    // approval gate; the user authorized going straight to planning.
    if app.review_policy == teshi_agent::pipeline::ReviewPolicy::Direct {
        anyhow::bail!(
            "Direct (no-review) generation does not persist test points; call `generate_plan` directly instead of `propose_test_points`"
        );
    }
    generation_is_paused(app)?;
    reload_requirement_store(app)?;
    if app.pipeline_requirement.is_none()
        && !matches!(
            app.generation_stage,
            teshi_agent::pipeline::GenerationStage::GeneratingTestPoints
                | teshi_agent::pipeline::GenerationStage::ReviewingTestPoints
        )
    {
        anyhow::bail!(
            "propose_test_points requires submitted requirements (call submit_requirements first)"
        );
    }

    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let items = args
        .get("test_points")
        .and_then(|v| v.as_array())
        .context("missing 'test_points' array")?;
    if items.is_empty() {
        anyhow::bail!("propose_test_points requires at least one test point");
    }

    ensure_authoring_artifacts(app);
    let scope = active_or_default_scope(app);
    let submitted_refs = app
        .pipeline_requirement
        .as_ref()
        .map(|requirement| requirement.source_refs.clone())
        .unwrap_or_default();
    let artifacts = app
        .authoring_ui
        .artifacts
        .as_mut()
        .context("authoring artifacts unavailable")?;

    let mut id_allocation_pool = artifacts.test_points.test_points.clone();
    let mut proposed = Vec::with_capacity(items.len());
    let mut proposed_ids = HashSet::new();
    for item in items {
        let test_point = parse_proposed_test_point(
            item,
            &id_allocation_pool,
            &artifacts.documents,
            artifacts.index.store_id.clone(),
        )?;
        if !proposed_ids.insert(test_point.id.clone()) {
            anyhow::bail!(
                "propose_test_points contains duplicate id '{}'",
                test_point.id
            );
        }
        id_allocation_pool.push(test_point.clone());
        proposed.push(test_point);
    }
    if let Some(scope) = scope.as_ref() {
        teshi_agent::pipeline::validate_test_point_links_in_scope(
            &proposed,
            scope,
            &artifacts.index,
        )
        .map_err(|err| anyhow::anyhow!(err))?;
        teshi_agent::pipeline::revalidate_source_refs(
            &submitted_refs,
            scope,
            &artifacts.index,
            &artifacts.documents,
        )
        .map_err(|err| anyhow::anyhow!(err))?;
    }
    let mut created_ids = Vec::new();
    for tp in proposed {
        created_ids.push(tp.id.clone());
        // Replace existing id if re-proposing; otherwise append.
        if let Some(idx) = artifacts
            .test_points
            .test_points
            .iter()
            .position(|existing| existing.id == tp.id)
        {
            let mut replacement = tp;
            replacement.scenario_refs =
                std::mem::take(&mut artifacts.test_points.test_points[idx].scenario_refs);
            artifacts.test_points.test_points[idx] = replacement;
        } else {
            artifacts.test_points.test_points.push(tp);
        }
    }

    teshi_engine::save_test_points(&app.project.root_dir, &artifacts.test_points)
        .context("persist test points")?;
    app.test_points_ui.rebuild_tree(Some(artifacts));

    app.generation_stage = teshi_agent::pipeline::GenerationStage::Planning;
    app.persist_generation_state()?;

    Ok(format!(
        "Persisted {} test point(s) in MindMap: {}. Ready immediately (no approval gate); call `generate_plan` or write scenarios directly.",
        created_ids.len(),
        created_ids.join(", ")
    ))
}

fn ensure_authoring_artifacts(app: &mut crate::app::App) {
    if app.authoring_ui.artifacts.is_none() {
        app.authoring_ui.artifacts = Some(teshi_core::authoring::AuthoringArtifacts {
            index: Default::default(),
            documents: Vec::new(),
            test_points: Default::default(),
            diagnostics: Vec::new(),
        });
        app.authoring_ui.discovered = true;
    }
}

fn parse_proposed_test_point(
    item: &serde_json::Value,
    existing: &[teshi_core::authoring::TestPoint],
    documents: &[teshi_core::authoring::RequirementDocumentContent],
    store_id: Option<teshi_core::authoring::RequirementStoreId>,
) -> Result<teshi_core::authoring::TestPoint> {
    let title = item
        .get("title")
        .and_then(|v| v.as_str())
        .context("test_points[].title is required")?
        .trim()
        .to_string();
    if title.is_empty() {
        anyhow::bail!("test_points[].title must be non-empty");
    }
    let objective = item
        .get("objective")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let hierarchy_segments: Vec<String> = item
        .get("hierarchy_path")
        .and_then(|v| v.as_array())
        .context("test_points[].hierarchy_path is required")?
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect();
    if hierarchy_segments.is_empty() {
        anyhow::bail!("test_points[].hierarchy_path must contain at least one non-empty segment");
    }

    let id = item
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| next_agent_test_point_id(existing));

    let preconditions = item
        .get("preconditions")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let expected_outcomes = item
        .get("expected_outcomes")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let requirement_links =
        parse_requirement_links(item.get("requirement_links"), documents, store_id)?;

    Ok(teshi_core::authoring::TestPoint {
        id,
        title,
        objective,
        preconditions,
        expected_outcomes,
        hierarchy_path: teshi_core::authoring::HierarchyPath::new(hierarchy_segments),
        review_state: teshi_core::authoring::ReviewState::Approved,
        requirement_links,
        scenario_refs: Vec::new(),
    })
}

fn next_agent_test_point_id(existing: &[teshi_core::authoring::TestPoint]) -> String {
    let mut max_n = 0u64;
    for tp in existing {
        if let Some(n) = tp.id.strip_prefix("tp-").and_then(|s| s.parse().ok()) {
            max_n = max_n.max(n);
        }
    }
    format!("tp-{}", max_n + 1)
}

fn parse_requirement_links(
    value: Option<&serde_json::Value>,
    documents: &[teshi_core::authoring::RequirementDocumentContent],
    store_id: Option<teshi_core::authoring::RequirementStoreId>,
) -> Result<Vec<teshi_core::authoring::RequirementLink>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let arr = value
        .as_array()
        .context("requirement_links must be an array")?;
    let mut links = Vec::new();
    for item in arr {
        let document_id = item
            .get("document_id")
            .and_then(|v| v.as_str())
            .context("requirement_links[].document_id is required")?
            .trim()
            .to_string();
        if document_id.is_empty() {
            anyhow::bail!("requirement_links[].document_id must be non-empty");
        }
        if let Some(raw_store) = item.get("store_id").and_then(|v| v.as_str()) {
            let parsed = teshi_core::authoring::RequirementStoreId::parse(raw_store)
                .map_err(|err| anyhow::anyhow!(err.to_string()))?;
            if let Some(expected) = store_id.as_ref()
                && &parsed != expected
            {
                anyhow::bail!(
                    "requirement link store '{parsed}' does not match the current store '{expected}'"
                );
            }
        }
        let document = documents
            .iter()
            .find(|document| document.meta.id == document_id)
            .with_context(|| {
                format!("requirement link references unknown document '{document_id}'")
            })?;
        let document_revision = match item.get("document_revision").and_then(|v| v.as_str()) {
            Some(rev) => {
                let rev = rev.trim().to_string();
                if rev != document.meta.revision.as_str() {
                    anyhow::bail!(
                        "requirement link revision '{}' does not match current revision '{}' for document '{}'",
                        rev,
                        document.meta.revision.as_str(),
                        document_id
                    );
                }
                rev
            }
            None => document.meta.revision.as_str().to_string(),
        };
        // Support doc-level links when position and quote are both omitted.
        if item.get("position").is_none() && item.get("quote").is_none() {
            links.push(teshi_core::authoring::RequirementLink {
                store_id: store_id.clone(),
                document_id,
                document_revision,
                position: teshi_core::authoring::TextRange::new(0, 0),
                quote: teshi_core::authoring::QuoteSelector::default(),
                resolution: teshi_core::authoring::ResolutionState::Resolved,
            });
            continue;
        }
        let position = item
            .get("position")
            .context("requirement_links[].position is required")?;
        let start = u32::try_from(
            position
                .get("start")
                .and_then(|v| v.as_u64())
                .context("requirement_links[].position.start is required")?,
        )
        .context("requirement_links[].position.start exceeds u32")?;
        let end = u32::try_from(
            position
                .get("end")
                .and_then(|v| v.as_u64())
                .context("requirement_links[].position.end is required")?,
        )
        .context("requirement_links[].position.end exceeds u32")?;
        if start >= end {
            anyhow::bail!("requirement_links[].position must be non-empty");
        }
        let quote_obj = item
            .get("quote")
            .context("requirement_links[].quote is required")?;
        let quote = quote_obj
            .get("quote")
            .and_then(|v| v.as_str())
            .context("requirement_links[].quote.quote is required")?
            .to_string();
        if quote.is_empty() {
            anyhow::bail!("requirement_links[].quote.quote must be non-empty");
        }
        let range = teshi_core::authoring::TextRange::new(start, end);
        let stripped_body = teshi_core::authoring::strip_markdown_frontmatter(&document.body);
        let selected_quote = teshi_core::authoring::slice_by_char_range(stripped_body, range)
            .with_context(|| {
                format!(
                    "requirement link range [{start}, {end}) is outside document '{}'",
                    document_id
                )
            })?;
        if selected_quote != quote {
            anyhow::bail!(
                "requirement link quote does not match range [{start}, {end}) in document '{}'",
                document_id
            );
        }
        let prefix = quote_obj
            .get("prefix")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let suffix = quote_obj
            .get("suffix")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        links.push(teshi_core::authoring::RequirementLink {
            store_id: store_id.clone(),
            document_id,
            document_revision,
            position: range,
            quote: teshi_core::authoring::QuoteSelector {
                quote,
                prefix,
                suffix,
            },
            resolution: teshi_core::authoring::ResolutionState::Resolved,
        });
    }
    Ok(links)
}

// ── generate_plan ───────────────────────────────────────────────────────────

fn execute_generate_plan(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    if matches!(
        app.generation_stage,
        teshi_agent::pipeline::GenerationStage::Gathering
            | teshi_agent::pipeline::GenerationStage::Idle
    ) {
        anyhow::bail!(
            "generate_plan requires submitted requirements first (current stage: {})",
            app.generation_stage.label()
        );
    }

    let plan: teshi_agent::pipeline::GenerationPlan = serde_json::from_str(args_json)
        .context("invalid plan JSON — expected a GenerationPlan object with a 'features' array")?;

    if plan.features.is_empty() {
        anyhow::bail!("plan must include at least one feature");
    }

    for feature in &plan.features {
        validate_relative_feature_path(&app.project.root_dir, &feature.file_name)?;
        if let Some(raw) = feature
            .language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            GherkinLanguages::global().resolve(raw).with_context(|| {
                format!(
                    "unsupported Gherkin language '{raw}' in plan for '{}'",
                    feature.file_name
                )
            })?;
        }
        if feature.scenarios.is_empty() {
            anyhow::bail!(
                "feature '{}' has no scenarios (each feature needs at least one)",
                feature.feature_name
            );
        }
    }

    let test_points = app
        .authoring_ui
        .artifacts
        .as_ref()
        .map(|a| a.test_points.test_points.as_slice())
        .unwrap_or(&[]);
    if let Err(errors) = teshi_agent::pipeline::validate_plan_test_point_ids_with_policy(
        &plan,
        test_points,
        app.review_policy,
    ) {
        anyhow::bail!("generate_plan rejected: {}", errors.join("; "));
    }

    app.pipeline_plan = Some(plan);
    app.generation_stage = teshi_agent::pipeline::GenerationStage::Writing;
    app.persist_generation_state()?;

    Ok("Plan accepted. Now use `create_feature_file` and `insert_scenario` to generate the feature files.".into())
}

// ── validate_feature ─────────────────────────────────────────────────────────

fn execute_validate_feature(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;

    let file_path_opt = args.get("file_path").and_then(|v| v.as_str());

    let mut issues = Vec::new();
    let mut selected_count = 0usize;
    for feature in app.feature_scope(file_path_opt) {
        let feature = feature?;
        selected_count += 1;
        let content = app
            .find_feature_idx_for_file(&feature.file_path.to_string_lossy())
            .and_then(|index| app.buffers.get(index))
            .map(|buffer| buffer.as_string())
            .map(Ok)
            .unwrap_or_else(|| {
                crate::lazy_features::read_content(&feature.file_path).map(|(_, source)| source)
            })
            .map_err(anyhow::Error::msg)?;
        issues.extend(teshi_agent::validator::validate_feature(
            &content,
            &feature.file_path,
        ));
        if issues.len() > 1000 {
            anyhow::bail!(
                "More than 1000 validation issues; narrow the file scope. Validation is incomplete."
            );
        }
    }
    if selected_count == 0 {
        anyhow::bail!("No matching Feature files in the discovered scope");
    }

    if issues.is_empty() {
        app.generation_stage = teshi_agent::pipeline::GenerationStage::Complete;
        app.persist_generation_state()?;
    }

    Ok(teshi_agent::validator::format_validation_result(&issues))
}

// ── Browser agent exploration tool handlers ──

fn execute_browser_snapshot(app: &mut crate::app::App) -> Result<String> {
    let response =
        execute_typed_browser_operation(app.find_project_dir(), |target, lease_token| {
            teshi_engine::BrowserOperation::GetPageSnapshot {
                target,
                lease_token,
            }
        })?;
    Ok(serde_json::to_string_pretty(&response)?)
}

fn execute_observe_page(app: &mut crate::app::App, agent_idx: usize) -> Result<String> {
    // A failed capture must not reuse a previous image as if it were current.
    app.agents[agent_idx].latest_visual_observation = None;
    let screenshot = execute_typed_browser_screenshot(app.find_project_dir())?;
    tracing::debug!(
        event = "visual_observation_created",
        observation_id = %screenshot.observation_id,
        byte_length = screenshot.image.len(),
        media_type = %screenshot.media_type,
        url = screenshot.url.as_deref().unwrap_or(""),
        title = screenshot.title.as_deref().unwrap_or(""),
    );
    app.agents[agent_idx].latest_visual_observation = Some(screenshot);
    Ok("Visual observation captured successfully.".into())
}

fn execute_typed_browser_screenshot(
    project_root: &std::path::Path,
) -> Result<teshi_engine::BrowserScreenshot> {
    let client = browser_client(project_root).map_err(|error| {
        anyhow::anyhow!("browser visual observation failed: no browser sidecar connected: {error}")
    })?;
    let sessions = client
        .execute(&teshi_engine::BrowserOperation::ListBrowserSessions)?
        .payload;
    let records = sessions
        .get("sessions")
        .and_then(serde_json::Value::as_array)
        .context("browser session discovery returned no sessions array")?;
    let eligible: Vec<_> = records
        .iter()
        .filter(|record| record.get("health").and_then(|value| value.as_str()) == Some("ready"))
        .collect();
    if eligible.len() != 1 {
        anyhow::bail!(
            "browser visual observation requires exactly one ready Profile; found {}",
            eligible.len()
        );
    }
    let record = eligible[0];
    let instance_id = record
        .pointer("/identity/extension_instance_id")
        .and_then(serde_json::Value::as_str)
        .context("browser session missing extension identity")?
        .to_string();
    let tab = record
        .get("windows")
        .and_then(serde_json::Value::as_array)
        .and_then(|windows| {
            windows.iter().find_map(|window| {
                let window_id = window.get("id")?.as_i64()?;
                window
                    .get("tabs")?
                    .as_array()?
                    .iter()
                    .find(|tab| tab.get("active").and_then(|value| value.as_bool()) == Some(true))
                    .and_then(|tab| Some((window_id, tab.get("id")?.as_i64()?)))
            })
        })
        .context("ready browser session has no active tab")?;
    let target = teshi_engine::BrowserTarget {
        extension_instance_id: instance_id.clone(),
        window_id: tab.0,
        tab_id: tab.1,
    };
    let lease = client
        .execute(&teshi_engine::BrowserOperation::AcquireBrowserLease {
            extension_instance_id: instance_id.clone(),
            owner_label: "teshi-tui-agent".into(),
            ttl_secs: 30,
        })?
        .payload;
    let lease_token = lease
        .get("lease_token")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            lease
                .pointer("/lease/lease_token")
                .and_then(serde_json::Value::as_str)
        })
        .context("browser lease response missing token")?
        .to_string();
    let result = client.capture_viewport_png(target, lease_token.clone());
    let _ = client.execute(&teshi_engine::BrowserOperation::ReleaseBrowserLease {
        extension_instance_id: instance_id,
        lease_token,
    });
    result
}

fn execute_browser_click(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let ref_id = args
        .get("ref")
        .and_then(|v| v.as_str())
        .context("missing 'ref'")?;
    let reference = if ref_id.starts_with('@') {
        ref_id.to_string()
    } else {
        format!("@{ref_id}")
    };
    let response =
        execute_typed_browser_operation(app.find_project_dir(), |target, lease_token| {
            teshi_engine::BrowserOperation::ExecuteBrowserAction {
                target,
                lease_token,
                action: teshi_engine::BrowserAction::Click,
                element: teshi_engine::BrowserElementInput {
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

fn execute_browser_type(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let ref_id = args
        .get("ref")
        .and_then(|v| v.as_str())
        .context("missing 'ref'")?;
    let text = args
        .get("text")
        .and_then(|v| v.as_str())
        .context("missing 'text'")?;
    let reference = if ref_id.starts_with('@') {
        ref_id.to_string()
    } else {
        format!("@{ref_id}")
    };
    let response =
        execute_typed_browser_operation(app.find_project_dir(), |target, lease_token| {
            teshi_engine::BrowserOperation::ExecuteBrowserAction {
                target,
                lease_token,
                action: teshi_engine::BrowserAction::Type,
                element: teshi_engine::BrowserElementInput {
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

fn execute_browser_assert(app: &mut crate::app::App, args_json: &str) -> Result<String> {
    let args: serde_json::Value =
        serde_json::from_str(args_json).context("invalid JSON arguments")?;
    let condition_type = args
        .get("condition_type")
        .and_then(|v| v.as_str())
        .context("missing 'condition_type'")?;
    let value = args
        .get("value")
        .and_then(|v| v.as_str())
        .context("missing 'value'")?;

    match condition_type {
        "text_visible" => {
            // Get snapshot and check for text in the page
            let snap_val =
                execute_typed_browser_operation(app.find_project_dir(), |target, lease_token| {
                    teshi_engine::BrowserOperation::GetPageSnapshot {
                        target,
                        lease_token,
                    }
                })?;
            if let Some(elements) = snap_val
                .get("interactive_elements")
                .and_then(|v| v.as_array())
            {
                for el in elements {
                    if let Some(text) = el.get("text").and_then(|v| v.as_str())
                        && text.contains(value)
                    {
                        return Ok(format!("assertion passed: text '{}' found on page", value));
                    }
                    if let Some(name) = el.get("name").and_then(|v| v.as_str())
                        && name.contains(value)
                    {
                        return Ok(format!(
                            "assertion passed: accessible name '{}' found on page",
                            value
                        ));
                    }
                }
            }
            Ok(format!(
                "assertion failed: text '{}' not found on page",
                value
            ))
        }
        "url_match" => {
            let snap_val =
                execute_typed_browser_operation(app.find_project_dir(), |target, lease_token| {
                    teshi_engine::BrowserOperation::GetPageSnapshot {
                        target,
                        lease_token,
                    }
                })?;
            if let Some(url) = snap_val.get("url").and_then(|v| v.as_str()) {
                let matches = url.contains(value) || url.starts_with(value);
                if matches {
                    return Ok(format!(
                        "assertion passed: URL '{}' contains '{}'",
                        url, value
                    ));
                }
                return Ok(format!(
                    "assertion failed: URL '{}' does not contain '{}'",
                    url, value
                ));
            }
            Ok("assertion failed: could not get current URL".to_string())
        }
        other => anyhow::bail!("unknown condition_type: {other}"),
    }
}

fn execute_browser_go_back(app: &mut crate::app::App) -> Result<String> {
    let response =
        execute_typed_browser_operation(app.find_project_dir(), |target, lease_token| {
            teshi_engine::BrowserOperation::GoBackBrowser {
                target,
                lease_token,
                timeout_ms: 15_000,
            }
        })?;
    Ok(serde_json::to_string_pretty(&response)?)
}

#[cfg(test)]
mod pipeline_gate_tests {
    use std::fs;
    use tempfile::tempdir;
    use teshi_agent::AgentHost;
    use teshi_agent::approval::ApprovalMode;
    use teshi_agent::pipeline::{GenerationStage, RequirementSourceScope};
    use teshi_core::authoring::{
        DocumentRevision, QuoteSelector, RequirementDocumentContent, RequirementDocumentIndex,
        RequirementDocumentMeta, RequirementIterationFilter, RequirementLink, RequirementStoreId,
        ResolutionState, ReviewState, ScenarioRef, TestPointsFile, TextRange,
    };

    fn app_in_temp_project() -> (crate::app::App, tempfile::TempDir) {
        let dir = tempdir().expect("tempdir");
        let feature = dir.path().join("sample.feature");
        fs::write(
            &feature,
            "Feature: Sample\n  Scenario: placeholder\n    Given noop\n",
        )
        .expect("write feature");
        let req_store = dir.path().join("requirement-store");
        fs::create_dir_all(&req_store).expect("requirement store");
        let app =
            crate::app::App::from_file(&feature, crate::config::load_config().unwrap(), req_store)
                .expect("open app");
        (app, dir)
    }

    fn persisted_test_points(dir: &tempfile::TempDir) -> TestPointsFile {
        let json =
            fs::read_to_string(dir.path().join("testpoints/testpoints.json")).expect("test points");
        serde_json::from_str(&json).expect("valid test points")
    }

    fn set_writing_plan(app: &mut crate::app::App, file_path: &str, scenarios: &[(&str, &[&str])]) {
        let scenarios: Vec<_> = scenarios
            .iter()
            .map(|(name, ids)| {
                serde_json::json!({
                    "name": name,
                    "steps": ["Given x"],
                    "test_point_ids": ids,
                })
            })
            .collect();
        app.pipeline_plan = Some(
            serde_json::from_value(serde_json::json!({
                "features": [{
                    "file_name": file_path,
                    "feature_name": "Sample",
                    "scenarios": scenarios,
                }]
            }))
            .expect("generation plan"),
        );
        app.generation_stage = GenerationStage::Writing;
    }

    #[test]
    fn submit_requirements_advances_to_generating_test_points() {
        let (mut app, _dir) = app_in_temp_project();
        let result = app
            .execute_tool(
                "submit_requirements",
                r#"{
                    "feature_name": "Auth",
                    "scenario_descriptions": ["user can log in"]
                }"#,
                "tc-1",
                0,
            )
            .expect("submit");
        assert!(result.contains("propose_test_points"));
        assert_eq!(app.generation_stage, GenerationStage::GeneratingTestPoints);
        assert!(
            app.pipeline_requirement
                .as_ref()
                .unwrap()
                .has_usable_sources()
        );
    }

    #[test]
    fn validate_feature_uses_accepted_buffer_edits_before_save() {
        let (mut app, dir) = app_in_temp_project();
        let original = fs::read_to_string(dir.path().join("sample.feature")).unwrap();
        let edited = "Feature: Sample\n  Scenario: Unsaved empty scenario\n";
        app.buffers[0] = crate::editor_buffer::EditorBuffer::from_string(edited.into());
        let result = app
            .execute_tool(
                "validate_feature",
                r#"{"file_path":"sample.feature"}"#,
                "validate",
                0,
            )
            .unwrap();
        assert!(result.contains("Unsaved empty scenario"), "{result}");
        assert_eq!(
            fs::read_to_string(dir.path().join("sample.feature")).unwrap(),
            original
        );
    }

    fn app_with_scoped_document(
        iteration: Option<&str>,
    ) -> (crate::app::App, tempfile::TempDir, RequirementStoreId) {
        let (mut app, dir) = app_in_temp_project();
        let store_id = RequirementStoreId::parse("reqstore-test").unwrap();
        let mut meta = RequirementDocumentMeta::new(
            "doc-1",
            "login.md",
            "Login",
            DocumentRevision::new("rev-1"),
        );
        meta.iteration = iteration.map(str::to_string);
        let body = "hello world";
        fs::write(app.requirements_root.join("login.md"), body).expect("write markdown");
        let index = RequirementDocumentIndex {
            version: 2,
            store_id: Some(store_id.clone()),
            documents: vec![meta.clone()],
            ..Default::default()
        };
        teshi_engine::save_requirement_document_index(&app.requirements_root, &index)
            .expect("persist store");
        app.authoring_ui = crate::authoring_tab::AuthoringUiState::load_from_project(
            &app.project.root_dir,
            &app.requirements_root,
        );
        app.generation_scope = Some(RequirementSourceScope {
            store_id: store_id.clone(),
            project_filter: Default::default(),
            iteration: match iteration {
                Some(name) => RequirementIterationFilter::Named(name.to_string()),
                None => RequirementIterationFilter::All,
            },
        });
        (app, dir, store_id)
    }

    #[test]
    fn list_and_read_requirement_documents_stay_in_scope() {
        let (mut app, _dir, store_id) = app_with_scoped_document(Some("Sprint 1"));
        let listed = app
            .execute_tool("list_requirement_documents", "{}", "tc-list", 0)
            .unwrap();
        assert!(listed.contains("doc-1"));
        assert!(listed.contains("Sprint 1"));
        let read = app
            .execute_tool(
                "read_requirement_document",
                &format!(r#"{{"document_id":"doc-1","store_id":"{store_id}"}}"#),
                "tc-read",
                0,
            )
            .unwrap();
        assert!(read.contains("hello world"));
        let wrong = app
            .execute_tool(
                "read_requirement_document",
                r#"{"document_id":"doc-1","store_id":"reqstore-other"}"#,
                "tc-wrong",
                0,
            )
            .unwrap_err();
        assert!(wrong.to_string().contains("outside the active scope"));
    }

    #[test]
    fn requirement_tools_reload_store_before_scope_checks() {
        let (mut app, _dir, store_id) = app_with_scoped_document(Some("Sprint 1"));
        let listed = app
            .execute_tool("list_requirement_documents", "{}", "tc-before", 0)
            .unwrap();
        assert!(listed.contains("doc-1"));

        let mut index: RequirementDocumentIndex = serde_json::from_str(
            &fs::read_to_string(app.requirements_root.join("_teshi.json")).unwrap(),
        )
        .unwrap();
        index.documents[0].iteration = Some("Sprint 2".into());
        teshi_engine::save_requirement_document_index(&app.requirements_root, &index).unwrap();

        let listed = app
            .execute_tool("list_requirement_documents", "{}", "tc-after", 0)
            .unwrap();
        assert_eq!(listed, "[]");
        let err = app
            .execute_tool(
                "read_requirement_document",
                &format!(r#"{{"document_id":"doc-1","store_id":"{store_id}"}}"#),
                "tc-read-stale",
                0,
            )
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("outside the active generation source scope")
                || err.to_string().contains("outside the active scope")
        );
    }

    #[test]
    fn submit_requirements_rejects_out_of_scope_and_wrong_store() {
        let (mut app, _dir, _store_id) = app_with_scoped_document(Some("Sprint 1"));
        let missing = app
            .execute_tool(
                "submit_requirements",
                r#"{"feature_name":"Auth","source_refs":[{"document_id":"missing"}]}"#,
                "tc-miss",
                0,
            )
            .unwrap_err();
        assert!(
            missing
                .to_string()
                .contains("outside the active generation source scope")
        );

        let wrong_store = app
            .execute_tool(
                "submit_requirements",
                r#"{"feature_name":"Auth","source_refs":[{"document_id":"doc-1","store_id":"reqstore-other"}]}"#,
                "tc-store",
                0,
            )
            .unwrap_err();
        assert!(
            wrong_store
                .to_string()
                .contains("does not match the active scope")
        );

        let ok = app
            .execute_tool(
                "submit_requirements",
                r#"{"feature_name":"Auth","source_refs":[{"document_id":"doc-1"}]}"#,
                "tc-ok",
                0,
            )
            .unwrap();
        assert!(ok.contains("propose_test_points"));
        let revision = &app.pipeline_requirement.as_ref().unwrap().source_refs[0];
        assert_eq!(revision.document_revision, "rev-1");
        assert!(revision.store_id.is_some());
    }

    #[test]
    fn propose_test_points_does_not_write_when_link_is_out_of_scope() {
        let (mut app, dir, store_id) = app_with_scoped_document(Some("Sprint 1"));
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","source_refs":[{"document_id":"doc-1"}]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        let err = app
            .execute_tool(
                "propose_test_points",
                r#"{"test_points":[{"title":"T","objective":"o","hierarchy_path":["A"],"requirement_links":[{"document_id":"doc-1","store_id":"reqstore-other","document_revision":"rev-1","position":{"start":0,"end":5},"quote":{"quote":"hello"}}]}]}"#,
                "tc-2",
                0,
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("does not match the current store")
                || err.to_string().contains("outside the active scope")
        );
        assert!(!dir.path().join("testpoints/testpoints.json").is_file());
        let _ = store_id;
    }

    #[test]
    fn propose_advances_directly_to_planning_as_approved() {
        let (mut app, dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        let result = app
            .execute_tool(
                "propose_test_points",
                r#"{
                    "test_points": [{
                        "title": "Valid login",
                        "hierarchy_path": ["Auth", "Login"]
                    }]
                }"#,
                "tc-2",
                0,
            )
            .expect("propose");
        assert!(result.contains("Ready immediately"));
        assert_eq!(app.generation_stage, GenerationStage::Planning);
        let tp = &app
            .authoring_ui
            .artifacts
            .as_ref()
            .unwrap()
            .test_points
            .test_points[0];
        assert_eq!(tp.review_state, ReviewState::Approved);
        assert!(tp.objective.is_empty());
        assert!(dir.path().join("testpoints/testpoints.json").is_file());
    }

    #[test]
    fn proposal_allocates_unique_ids_for_every_omitted_id() {
        let (mut app, dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();

        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[
                {"title":"First","objective":"o1","hierarchy_path":["A"]},
                {"title":"Second","objective":"o2","hierarchy_path":["A"]},
                {"title":"Third","objective":"o3","hierarchy_path":["A"]}
            ]}"#,
            "tc-2",
            0,
        )
        .unwrap();

        let ids: Vec<_> = persisted_test_points(&dir)
            .test_points
            .into_iter()
            .map(|test_point| test_point.id)
            .collect();
        assert_eq!(ids, vec!["tp-1", "tp-2", "tp-3"]);
    }

    #[test]
    fn proposal_rejects_invalid_requirement_links() {
        let document = RequirementDocumentContent {
            meta: RequirementDocumentMeta {
                iteration: None,
                priority: None,
                tags: Default::default(),
                projects: Default::default(),
                id: "doc-1".into(),
                path: "auth.md".into(),
                title: "Auth".into(),
                revision: DocumentRevision::new("rev-1"),
            },
            body: "Login required".into(),
        };
        let documents = vec![document];
        let cases = [
            (
                serde_json::json!({"document_id": "doc-1"}),
                "must be an array",
            ),
            (
                serde_json::json!([{
                    "document_id": "missing",
                    "document_revision": "rev-1",
                    "position": {"start": 0, "end": 5},
                    "quote": {"quote": "Login"}
                }]),
                "unknown document",
            ),
            (
                serde_json::json!([{
                    "document_id": "doc-1",
                    "document_revision": "old",
                    "position": {"start": 0, "end": 5},
                    "quote": {"quote": "Login"}
                }]),
                "does not match current revision",
            ),
            (
                serde_json::json!([{
                    "document_id": "doc-1",
                    "document_revision": "rev-1",
                    "position": {"start": 0, "end": 50},
                    "quote": {"quote": "Login"}
                }]),
                "outside document",
            ),
            (
                serde_json::json!([{
                    "document_id": "doc-1",
                    "document_revision": "rev-1",
                    "position": {"start": 0, "end": 5},
                    "quote": {"quote": "Logout"}
                }]),
                "does not match range",
            ),
        ];

        for (value, expected) in cases {
            let error = super::parse_requirement_links(Some(&value), &documents, None).unwrap_err();
            assert!(
                error.to_string().contains(expected),
                "expected '{expected}' in '{error}'"
            );
        }

        let valid = serde_json::json!([{
            "document_id": "doc-1",
            "document_revision": "rev-1",
            "position": {"start": 0, "end": 5},
            "quote": {"quote": "Login"}
        }]);
        let links = super::parse_requirement_links(Some(&valid), &documents, None).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].resolution, ResolutionState::Resolved);
    }

    #[test]
    fn generate_plan_succeeds_immediately_after_propose_test_points() {
        let (mut app, _dir) = app_in_temp_project();
        app.approval_mode = ApprovalMode::Bypass;
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"title":"t","hierarchy_path":["A"]}]}"#,
            "tc-2",
            0,
        )
        .unwrap();
        let ok = app
            .execute_tool(
                "generate_plan",
                r#"{
                    "features": [{
                        "file_name": "auth.feature",
                        "feature_name": "Auth",
                        "scenarios": [{
                            "name": "Login",
                            "steps": ["Given x"],
                            "test_point_ids": ["tp-1"]
                        }]
                    }]
                }"#,
                "tc-3",
                0,
            )
            .expect("plan without approval gate");
        assert!(ok.contains("Plan accepted"));
        assert_eq!(app.generation_stage, GenerationStage::Writing);
        assert_eq!(app.approval_mode, ApprovalMode::Bypass);
    }

    #[test]
    fn writing_tools_allow_planning_and_block_only_gathering() {
        let (mut app, _dir) = app_in_temp_project();
        app.approval_mode = ApprovalMode::Bypass;
        let file_path = app.project.features[0]
            .file_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let insert_args =
            format!(r#"{{"file_path":"{file_path}","scenario_name":"Login","steps":["Given x"]}}"#);

        app.generation_stage = GenerationStage::Gathering;
        let insert_error = app
            .execute_tool("insert_scenario", &insert_args, "tc-insert", 0)
            .unwrap_err();
        assert!(insert_error.to_string().contains("blocked"));

        let create_error = app
            .execute_tool(
                "create_feature_file",
                r#"{"file_name":"blocked.feature","feature_name":"Blocked"}"#,
                "tc-create",
                0,
            )
            .unwrap_err();
        assert!(create_error.to_string().contains("blocked"));

        app.generation_stage = GenerationStage::Planning;
        app.execute_tool("insert_scenario", &insert_args, "tc-insert-ok", 0)
            .expect("direct insert after proposing test points");
        assert_eq!(app.pending_agent_changes.len(), 1);
    }

    #[test]
    fn re_proposing_a_test_point_updates_title_and_hierarchy() {
        let (mut app, _dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-login","title":"Original","objective":"o","hierarchy_path":["A"]}]}"#,
            "tc-2",
            0,
        )
        .unwrap();

        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-login","title":"Changed","objective":"new","hierarchy_path":["B"]}]}"#,
            "tc-3",
            0,
        )
        .unwrap();

        let tp = &app
            .authoring_ui
            .artifacts
            .as_ref()
            .unwrap()
            .test_points
            .test_points[0];
        assert_eq!(tp.review_state, ReviewState::Approved);
        assert_eq!(tp.title, "Changed");
        assert_eq!(tp.hierarchy_path.as_slice(), &["B"]);
    }

    #[test]
    fn re_proposing_preserves_existing_scenario_references() {
        let (mut app, _dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-login","title":"Original","objective":"o","hierarchy_path":["A"]}]}"#,
            "tc-2",
            0,
        )
        .unwrap();
        app.authoring_ui
            .artifacts
            .as_mut()
            .unwrap()
            .test_points
            .test_points[0]
            .scenario_refs
            .push(ScenarioRef {
                feature_path: "sample.feature".into(),
                scenario_name: Some("Login".into()),
                scenario_line: Some(2),
            });

        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-login","title":"Updated","objective":"new","hierarchy_path":["B"]}]}"#,
            "tc-3",
            0,
        )
        .unwrap();

        let test_point = &app
            .authoring_ui
            .artifacts
            .as_ref()
            .unwrap()
            .test_points
            .test_points[0];
        assert_eq!(test_point.title, "Updated");
        assert_eq!(test_point.scenario_refs.len(), 1);
        assert_eq!(
            test_point.scenario_refs[0].scenario_name.as_deref(),
            Some("Login")
        );
    }

    #[test]
    fn propose_then_generate_plan_accepts_test_point_ids_immediately() {
        let (mut app, _dir) = app_in_temp_project();
        app.approval_mode = ApprovalMode::Auto;
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-login","title":"t","objective":"o","hierarchy_path":["A"]}]}"#,
            "tc-2",
            0,
        )
        .unwrap();
        assert_eq!(app.generation_stage, GenerationStage::Planning);

        let ok = app
            .execute_tool(
                "generate_plan",
                r#"{"features":[{"file_name":"a.feature","feature_name":"A","scenarios":[{"name":"S","steps":["Given x"],"test_point_ids":["tp-login"]}]}]}"#,
                "tc-3",
                0,
            )
            .expect("plan immediately after propose_test_points");
        assert!(ok.contains("Plan accepted"));
        assert_eq!(app.generation_stage, GenerationStage::Writing);
    }

    #[test]
    fn direct_policy_generates_feature_without_persisted_test_points() {
        use teshi_agent::pipeline::ReviewPolicy;
        let (mut app, _dir) = app_in_temp_project();
        app.review_policy = ReviewPolicy::Direct;

        // Gathering advances straight to Planning under Direct (no gate stage).
        let submit = app
            .execute_tool(
                "submit_requirements",
                r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
                "tc-1",
                0,
            )
            .unwrap();
        assert!(submit.contains("Direct"));
        assert_eq!(app.generation_stage, GenerationStage::Planning);

        // Direct must not persist test points: propose_test_points is refused.
        let err = app
            .execute_tool(
                "propose_test_points",
                r#"{"test_points":[{"id":"tp-x","title":"t","objective":"o","hierarchy_path":["A"]}]}"#,
                "tc-2",
                0,
            )
            .unwrap_err();
        assert!(err.to_string().contains("does not persist test points"));
        assert!(
            app.authoring_ui
                .artifacts
                .as_ref()
                .is_none_or(|a| a.test_points.test_points.is_empty())
        );

        // A plan with empty/omitted test_point_ids is accepted.
        let plan_ok = app
            .execute_tool(
                "generate_plan",
                r#"{"features":[{"file_name":"sample.feature","feature_name":"Sample","scenarios":[{"name":"Login","steps":["Given x","When y","Then z"]}]}]}"#,
                "tc-3",
                0,
            )
            .unwrap();
        assert!(plan_ok.contains("Plan accepted"));
        assert_eq!(app.generation_stage, GenerationStage::Writing);

        // Writing embeds no @teshi-tp tags and fabricates no approvals.
        let file_path = app.project.features[0]
            .file_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let args = format!(
            r#"{{"file_path":"{file_path}","scenario_name":"Login","steps":["Given x","When y","Then z"]}}"#
        );
        app.execute_tool("insert_scenario", &args, "tc-4", 0)
            .unwrap();
        let pending = &app.pending_agent_changes[0];
        match &pending.mutation {
            crate::app::AgentMutation::InsertAfterLine { text, .. } => {
                assert!(!text.contains("@teshi-tp:"));
                assert!(text.contains("Scenario: Login"));
            }
            _ => panic!("expected InsertAfterLine"),
        }
    }

    #[test]
    fn generate_plan_rejects_unknown_and_rejected_ids() {
        let (mut app, _dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-1","title":"t","objective":"o","hierarchy_path":["A"]}]}"#,
            "tc-2",
            0,
        )
        .unwrap();
        assert_eq!(app.generation_stage, GenerationStage::Planning);

        let err = app
            .execute_tool(
                "generate_plan",
                r#"{"features":[{"file_name":"a.feature","feature_name":"A","scenarios":[{"name":"S","steps":["Given x"],"test_point_ids":["missing"]}]}]}"#,
                "tc-3",
                0,
            )
            .unwrap_err();
        assert!(err.to_string().contains("unknown"));

        // Reject then try plan
        let tp = &mut app
            .authoring_ui
            .artifacts
            .as_mut()
            .unwrap()
            .test_points
            .test_points[0];
        tp.review_state = ReviewState::Rejected;
        let err = app
            .execute_tool(
                "generate_plan",
                r#"{"features":[{"file_name":"a.feature","feature_name":"A","scenarios":[{"name":"S","steps":["Given x"],"test_point_ids":["tp-1"]}]}]}"#,
                "tc-4",
                0,
            )
            .unwrap_err();
        assert!(err.to_string().contains("Rejected") || err.to_string().contains("rejected"));
    }

    #[test]
    fn restart_restores_planning_without_review_gate() {
        let (mut app, dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-1","title":"t","objective":"o","hierarchy_path":["A"]}]}"#,
            "tc-2",
            0,
        )
        .unwrap();
        assert_eq!(app.generation_stage, GenerationStage::Planning);

        // Simulate restart by reopening the same project root
        let feature = dir.path().join("sample.feature");
        let restored = crate::app::App::from_file(
            &feature,
            crate::config::load_config().unwrap(),
            teshi_engine::requirements_data_dir(None).unwrap_or_default(),
        )
        .unwrap();
        assert_eq!(restored.generation_stage, GenerationStage::Planning);
        let tp = &restored
            .authoring_ui
            .artifacts
            .as_ref()
            .unwrap()
            .test_points
            .test_points
            .iter()
            .find(|tp| tp.id == "tp-1")
            .unwrap();
        assert_eq!(tp.review_state, ReviewState::Approved);
    }

    #[test]
    fn continue_key_bound_on_test_points_tab() {
        use crate::app::{MainTab, MindMapFocus, ViewStage};
        use crate::authoring_tab::RequirementsFocus;
        use crate::keymap::{Action, KeyContext};
        use crate::test_points_tab::TestPointsFocus;
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let context = KeyContext {
            step_keyword_picker_active: false,
            step_input_active: false,
            external_change_prompt_active: false,
            agent_change_prompt_active: false,
            active_tab: MainTab::TestPoints,
            view_stage: ViewStage::TreeOnly,
            explore_edit_mode: false,
            pending_char: None,
            mindmap_focus: MindMapFocus::Main,
            mindmap_ai_panel_visible: false,
            ai_input_focused: false,
            ai_sidebar_focused: false,
            ai_sidebar_visible: false,
            slash_suggestion_active: false,
            mention_popup_active: false,
            auth_panel_active: false,
            model_panel_active: false,
            model_panel_adding: false,
            session_panel_active: false,
            history_search_active: false,
            composer_editor_active: false,
            change_summary_visible: false,
            ai_status_waiting: false,
            scenario_dropdown_open: false,
            approval_panel_active: false,
            agent_profile_panel_active: false,
            agent_panel_search_active: false,
            requirements_focus: RequirementsFocus::Tree,
            requirements_editor_mode: crate::authoring_tab::RequirementsEditorMode::Browse,
            requirements_linked_mode: crate::authoring_tab::LinkedMindMapMode::Readonly,
            test_points_focus: TestPointsFocus::Tree,
            test_points_editing: false,
            delete_confirmation_active: false,
            requirements_overlay_active: false,
            requirements_text_overlay: false,
            requirements_list_overlay: false,
            generation_scope_prompt_active: false,
            quit_pending_confirm: false,
            ai_interrupt_confirm: false,
            acp_permission_pending: false,
            project_switch_active: false,
            command_line_active: false,
            ai_composer_button_focused: false,
            has_copyable_selection: false,
        };
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
                context
            ),
            Some(Action::TpGenerateFeature)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                context
            ),
            Some(Action::TpAddChild)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('S'), KeyModifiers::SHIFT),
                context
            ),
            Some(Action::TpSyncFromFeatures)
        );
        assert_eq!(
            Action::from_key_event(
                KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
                context
            ),
            Some(Action::TpRunTestPoint)
        );
    }

    #[test]
    fn insert_scenario_encodes_teshi_tp_tags() {
        let (mut app, _dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[
                {"id":"tp-1","title":"First","objective":"o","hierarchy_path":["A"]},
                {"id":"tp-2","title":"Second","objective":"o","hierarchy_path":["A"]}
            ]}"#,
            "tc-2",
            0,
        )
        .unwrap();
        for test_point in &mut app
            .authoring_ui
            .artifacts
            .as_mut()
            .unwrap()
            .test_points
            .test_points
        {
            test_point.review_state = ReviewState::Approved;
        }
        let file_path = app.project.features[0]
            .file_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        set_writing_plan(&mut app, &file_path, &[("Login", &["tp-1", "tp-2"])]);
        let args = format!(
            r#"{{"file_path":"{file_path}","scenario_name":"Login","steps":["Given x"],"tags":["@smoke"],"test_point_ids":["tp-1","tp-2"]}}"#
        );
        app.execute_tool("insert_scenario", &args, "tc-3", 0)
            .expect("insert");
        let pending = &app.pending_agent_changes[0];
        match &pending.mutation {
            crate::app::AgentMutation::InsertAfterLine { text, .. } => {
                assert!(text.contains("@teshi-tp:tp-1"));
                assert!(text.contains("@teshi-tp:tp-2"));
                assert!(text.contains("@smoke"));
                assert!(text.contains("Scenario: Login"));
            }
            _ => panic!("expected InsertAfterLine"),
        }
    }

    #[test]
    fn insert_scenario_rechecks_plan_and_current_test_point_state() {
        let (mut app, _dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-login","title":"Login","objective":"o","hierarchy_path":["A"]}]}"#,
            "tc-2",
            0,
        )
        .unwrap();
        let file_path = app.project.features[0]
            .file_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        set_writing_plan(&mut app, &file_path, &[("Login", &["tp-login"])]);

        let unplanned = format!(
            r#"{{"file_path":"{file_path}","scenario_name":"Login","steps":["Given x"],"test_point_ids":["arbitrary"]}}"#
        );
        let error = app
            .execute_tool("insert_scenario", &unplanned, "tc-unplanned", 0)
            .unwrap_err();
        assert!(error.to_string().contains("exactly match"));

        let off_plan_path = format!(
            r#"{{"file_path":"nested/{file_path}","scenario_name":"Login","steps":["Given x"],"test_point_ids":["tp-login"]}}"#
        );
        let error = app
            .execute_tool("insert_scenario", &off_plan_path, "tc-off-plan", 0)
            .unwrap_err();
        assert!(error.to_string().contains("not in the accepted plan"));

        let planned = format!(
            r#"{{"file_path":"{file_path}","scenario_name":"Login","steps":["Given x"],"test_point_ids":["tp-login"]}}"#
        );
        let test_point = &mut app
            .authoring_ui
            .artifacts
            .as_mut()
            .unwrap()
            .test_points
            .test_points[0];
        test_point.review_state = ReviewState::Rejected;

        let error = app
            .execute_tool("insert_scenario", &planned, "tc-rejected", 0)
            .unwrap_err();
        assert!(error.to_string().contains("Rejected"));
        assert!(app.pending_agent_changes.is_empty());

        let test_point = &mut app
            .authoring_ui
            .artifacts
            .as_mut()
            .unwrap()
            .test_points
            .test_points[0];
        test_point.review_state = ReviewState::Proposed;
        test_point.requirement_links.push(RequirementLink {
            store_id: None,
            document_id: "doc-1".into(),
            document_revision: "rev-1".into(),
            position: TextRange::new(0, 5),
            quote: QuoteSelector {
                quote: "Login".into(),
                prefix: String::new(),
                suffix: String::new(),
            },
            resolution: ResolutionState::Stale,
        });
        app.execute_tool("insert_scenario", &planned, "tc-stale-ok", 0)
            .expect("stale/proposed test points remain writable without review gate");
        assert_eq!(app.pending_agent_changes.len(), 1);
    }

    #[test]
    fn scenario_refs_are_persisted_only_after_acceptance() {
        let (mut app, dir) = app_in_temp_project();
        app.execute_tool(
            "submit_requirements",
            r#"{"feature_name":"Auth","scenario_descriptions":["login"]}"#,
            "tc-1",
            0,
        )
        .unwrap();
        app.execute_tool(
            "propose_test_points",
            r#"{"test_points":[{"id":"tp-login","title":"Login","objective":"o","hierarchy_path":["A"]}]}"#,
            "tc-2",
            0,
        )
        .unwrap();

        let file_path = app.project.features[0]
            .file_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        set_writing_plan(
            &mut app,
            &file_path,
            &[
                ("Rejected Login", &["tp-login"]),
                ("Accepted Login", &["tp-login"]),
            ],
        );
        let rejected_args = format!(
            r#"{{"file_path":"{file_path}","scenario_name":"Rejected Login","steps":["Given x"],"test_point_ids":["tp-login"]}}"#
        );
        app.execute_tool("insert_scenario", &rejected_args, "tc-reject", 0)
            .unwrap();
        assert!(
            persisted_test_points(&dir).test_points[0]
                .scenario_refs
                .is_empty()
        );
        app.reject_agent_change();
        assert!(
            persisted_test_points(&dir).test_points[0]
                .scenario_refs
                .is_empty()
        );

        let accepted_args = format!(
            r#"{{"file_path":"{file_path}","scenario_name":"Accepted Login","steps":["Given x"],"test_point_ids":["tp-login"]}}"#
        );
        app.execute_tool("insert_scenario", &accepted_args, "tc-accept", 0)
            .unwrap();
        app.authoring_ui
            .artifacts
            .as_mut()
            .unwrap()
            .test_points
            .test_points[0]
            .review_state = ReviewState::Rejected;
        let error = app.accept_agent_change().unwrap_err();
        assert!(
            error
                .to_string()
                .contains("traceability changed while awaiting acceptance")
        );
        assert_eq!(app.pending_agent_changes.len(), 1);
        app.authoring_ui
            .artifacts
            .as_mut()
            .unwrap()
            .test_points
            .test_points[0]
            .review_state = ReviewState::Approved;
        app.accept_agent_change().expect("accept scenario");

        let in_memory = &app
            .authoring_ui
            .artifacts
            .as_ref()
            .unwrap()
            .test_points
            .test_points[0]
            .scenario_refs;
        assert_eq!(in_memory.len(), 1);
        assert_eq!(
            in_memory[0].scenario_name.as_deref(),
            Some("Accepted Login")
        );
        let persisted = persisted_test_points(&dir);
        assert_eq!(persisted.test_points[0].scenario_refs, *in_memory);
    }

    #[test]
    fn create_feature_file_writes_language_header_and_localized_keywords() {
        let (mut app, dir) = app_in_temp_project();
        app.generation_stage = GenerationStage::Writing;
        app.execute_tool(
            "create_feature_file",
            r#"{
                "file_name": "features/zh-CN/工作区/工作区TUI管理.feature",
                "feature_name": "工作区 TUI 管理",
                "language": "zh-CN",
                "tags": ["@tui"],
                "description": ["在 AI 聊天标签页管理工作区。"],
                "background_steps": ["假如 隔离的工作区注册表目录"]
            }"#,
            "tc-create-zh",
            0,
        )
        .expect("create localized feature");
        app.accept_agent_change().expect("accept created file");

        let created_path = dir
            .path()
            .join("features/zh-CN/工作区/工作区TUI管理.feature");
        let content = fs::read_to_string(&created_path).expect("written on disk");
        assert_eq!(
            content,
            "# language: zh-CN\n\n@tui\n功能: 工作区 TUI 管理\n  在 AI 聊天标签页管理工作区。\n\n  背景:\n    假如 隔离的工作区注册表目录\n"
        );

        let inspected = app
            .execute_tool(
                "get_feature_content",
                r#"{"file_path":"features/zh-CN/工作区/工作区TUI管理.feature"}"#,
                "tc-get",
                0,
            )
            .expect("get_feature_content");
        assert!(inspected.contains("Feature: 工作区 TUI 管理 (zh-CN)"));
        assert!(inspected.contains("Background (line 7):"));
        assert!(inspected.contains("[Given] 假如 隔离的工作区注册表目录"));
    }

    #[test]
    fn create_feature_file_infers_language_from_sibling_path_and_steps_and_rejects_unknown() {
        let (mut app, dir) = app_in_temp_project();
        app.generation_stage = GenerationStage::Writing;

        // Unsupported explicit language fails loudly.
        let err = app
            .execute_tool(
                "create_feature_file",
                r#"{"file_name":"bad.feature","feature_name":"Bad","language":"klingon"}"#,
                "tc-bad",
                0,
            )
            .unwrap_err();
        assert!(err.to_string().contains("unsupported Gherkin language"));

        // Infers zh-CN from Chinese background steps even on an English project.
        app.execute_tool(
            "create_feature_file",
            r#"{
                "file_name": "inferred_steps.feature",
                "feature_name": "登录",
                "background_steps": ["假如 存在已注册用户"]
            }"#,
            "tc-steps",
            0,
        )
        .expect("infer from steps");
        match &app.pending_agent_changes[0].mutation {
            crate::app::AgentMutation::CreateFile { text, .. } => {
                assert!(text.starts_with("# language: zh-CN\n\n"));
                assert!(text.contains("功能: 登录\n"));
                assert!(text.contains("  背景:\n    假如 存在已注册用户\n"));
            }
            _ => panic!("expected CreateFile"),
        }
        app.reject_agent_change();

        // Infers zh-CN from sibling file in the same directory when background_steps are omitted.
        let sibling_dir = dir.path().join("nested");
        fs::create_dir_all(&sibling_dir).unwrap();
        let sibling_path = sibling_dir.join("sibling.feature");
        let sibling_content = "# language: zh-CN\n\n功能: 已有功能\n";
        fs::write(&sibling_path, sibling_content).unwrap();
        app.project
            .features
            .push(teshi_core::gherkin::parse_feature(
                sibling_content,
                sibling_path,
            ));
        app.buffers
            .push(crate::editor_buffer::EditorBuffer::from_string(
                sibling_content.into(),
            ));

        app.execute_tool(
            "create_feature_file",
            r#"{"file_name":"nested/child.feature","feature_name":"子功能"}"#,
            "tc-sibling",
            0,
        )
        .expect("infer from sibling");
        match &app.pending_agent_changes[0].mutation {
            crate::app::AgentMutation::CreateFile { text, .. } => {
                assert!(text.starts_with("# language: zh-CN\n\n功能: 子功能\n"));
            }
            _ => panic!("expected CreateFile"),
        }
        app.reject_agent_change();

        // Infers zh-CN from multi-subtag locale path segment when no siblings exist.
        app.execute_tool(
            "create_feature_file",
            r#"{"file_name":"features/zh-CN/新模块/特性.feature","feature_name":"特性"}"#,
            "tc-path",
            0,
        )
        .expect("infer from path");
        match &app.pending_agent_changes[0].mutation {
            crate::app::AgentMutation::CreateFile { text, .. } => {
                assert!(text.starts_with("# language: zh-CN\n\n功能: 特性\n"));
            }
            _ => panic!("expected CreateFile"),
        }
        app.reject_agent_change();

        // Defaults to # language: en on English project.
        app.execute_tool(
            "create_feature_file",
            r#"{"file_name":"default_en.feature","feature_name":"English Feature"}"#,
            "tc-en",
            0,
        )
        .expect("default en");
        match &app.pending_agent_changes[0].mutation {
            crate::app::AgentMutation::CreateFile { text, .. } => {
                assert!(text.starts_with("# language: en\n\nFeature: English Feature\n"));
            }
            _ => panic!("expected CreateFile"),
        }
    }

    #[test]
    fn insert_scenario_uses_target_language_and_supports_outlines_with_examples() {
        let (mut app, _dir) = app_in_temp_project();
        app.generation_stage = GenerationStage::Writing;

        app.execute_tool(
            "create_feature_file",
            r#"{
                "file_name": "zh_workspace.feature",
                "feature_name": "工作区管理",
                "language": "zh-CN",
                "background_steps": ["假如 隔离的工作区注册表目录"]
            }"#,
            "tc-create",
            0,
        )
        .unwrap();
        app.accept_agent_change().unwrap();

        // Regular scenario uses 场景:
        app.execute_tool(
            "insert_scenario",
            r#"{
                "file_path": "zh_workspace.feature",
                "scenario_name": "斜杠命令打开工作区面板",
                "steps": [
                    "假如 处于 AI 聊天标签页",
                    "当 输入斜杠命令 /workspace",
                    "那么 显示工作区管理面板"
                ],
                "tags": ["@tui"]
            }"#,
            "tc-normal",
            0,
        )
        .unwrap();
        app.accept_agent_change().unwrap();

        // Outline using examples_headers + examples_rows infers is_outline and emits 场景大纲: / 例子:
        app.execute_tool(
            "insert_scenario",
            r#"{
                "file_path": "zh_workspace.feature",
                "scenario_name": "切换工作区目录",
                "steps": [
                    "假如 存在目录 <目录>",
                    "当 切换到 <目录>",
                    "那么 页眉显示 <期望>"
                ],
                "examples_headers": ["目录", "期望"],
                "examples_rows": [
                    ["alpha", "demo/alpha"],
                    ["beta", "demo/beta"]
                ]
            }"#,
            "tc-outline",
            0,
        )
        .unwrap();
        app.accept_agent_change().unwrap();

        // Outline using multi-table `examples` with tags
        app.execute_tool(
            "insert_scenario",
            r#"{
                "file_path": "zh_workspace.feature",
                "scenario_name": "校验表单输入",
                "is_outline": true,
                "steps": [
                    "假如 打开新建弹窗",
                    "当 输入名称 <名称>",
                    "那么 提示 <结果>"
                ],
                "examples": [
                    {
                        "tags": ["@valid"],
                        "headers": ["名称", "结果"],
                        "rows": [["demo", "成功"]]
                    },
                    {
                        "tags": ["@invalid"],
                        "headers": ["名称", "结果"],
                        "rows": [["", "名称不能为空"]]
                    }
                ]
            }"#,
            "tc-multi-ex",
            0,
        )
        .unwrap();
        app.accept_agent_change().unwrap();

        let inspected = app
            .execute_tool(
                "get_feature_content",
                r#"{"file_path":"zh_workspace.feature"}"#,
                "tc-inspect",
                0,
            )
            .unwrap();
        assert!(inspected.contains("Scenarios: 3"));
        assert!(inspected.contains("[0] Scenario: 斜杠命令打开工作区面板"));
        assert!(inspected.contains("[1] Scenario Outline: 切换工作区目录"));
        assert!(inspected.contains("| alpha | demo/alpha |"));
        assert!(inspected.contains("[2] Scenario Outline: 校验表单输入"));
        assert!(inspected.contains("Examples [1]"));

        let validation = app
            .execute_tool(
                "validate_feature",
                r#"{"file_path":"zh_workspace.feature"}"#,
                "tc-val",
                0,
            )
            .unwrap();
        assert!(
            validation.contains("No validation issues found"),
            "unexpected validation output: {validation}"
        );

        // Rename preserves localized keyword
        app.execute_tool(
            "rename_scenario",
            r#"{
                "file_path": "zh_workspace.feature",
                "scenario_name": "斜杠命令打开工作区面板",
                "new_name": "斜杠命令打开面板"
            }"#,
            "tc-rename",
            0,
        )
        .unwrap();
        match &app.pending_agent_changes[0].mutation {
            crate::app::AgentMutation::ReplaceLine { new_text, .. } => {
                assert_eq!(new_text, "  场景: 斜杠命令打开面板");
            }
            _ => panic!("expected ReplaceLine"),
        }
        app.reject_agent_change();

        // Rejects mismatched row width or is_outline=false with examples
        let row_err = app
            .execute_tool(
                "insert_scenario",
                r#"{
                    "file_path": "zh_workspace.feature",
                    "scenario_name": "坏表格",
                    "steps": ["假如 <x>"],
                    "examples_headers": ["a", "b"],
                    "examples_rows": [["only_one"]]
                }"#,
                "tc-bad-row",
                0,
            )
            .unwrap_err();
        assert!(row_err.to_string().contains("expected 2"));

        let conflict_err = app
            .execute_tool(
                "insert_scenario",
                r#"{
                    "file_path": "zh_workspace.feature",
                    "scenario_name": "冲突",
                    "is_outline": false,
                    "steps": ["假如 <x>"],
                    "examples_headers": ["a"],
                    "examples_rows": [["1"]]
                }"#,
                "tc-conflict",
                0,
            )
            .unwrap_err();
        assert!(conflict_err.to_string().contains("is_outline"));

        // Rejects unescaped table delimiters (`|`) and line breaks (`\n`, `\r`) in headers/cells.
        let pipe_err = app
            .execute_tool(
                "insert_scenario",
                r#"{
                    "file_path": "zh_workspace.feature",
                    "scenario_name": "管道符",
                    "steps": ["假如 <x>"],
                    "examples_headers": ["a"],
                    "examples_rows": [["bad|cell"]]
                }"#,
                "tc-pipe",
                0,
            )
            .unwrap_err();
        assert!(pipe_err.to_string().contains("'|'"));

        let newline_err = app
            .execute_tool(
                "insert_scenario",
                r#"{
                    "file_path": "zh_workspace.feature",
                    "scenario_name": "换行符",
                    "steps": ["假如 <x>"],
                    "examples_headers": ["bad\nheader"],
                    "examples_rows": [["1"]]
                }"#,
                "tc-newline",
                0,
            )
            .unwrap_err();
        assert!(newline_err.to_string().contains("newline"));

        let cr_err = app
            .execute_tool(
                "insert_scenario",
                r#"{
                    "file_path": "zh_workspace.feature",
                    "scenario_name": "回车符",
                    "steps": ["假如 <x>"],
                    "examples_headers": ["a"],
                    "examples_rows": [["line1\rline2"]]
                }"#,
                "tc-cr",
                0,
            )
            .unwrap_err();
        assert!(cr_err.to_string().contains("carriage return"));
    }

    #[test]
    fn create_feature_file_and_plan_reject_traversal_absolute_and_empty_stem_paths() {
        let (mut app, _tmp) = app_in_temp_project();
        app.generation_stage = GenerationStage::Writing;
        let bad_paths = [
            "/tmp/pwn.feature",
            "../../outside/pwn.feature",
            "nested/../../outside.feature",
            ".feature",
            "sub/.feature",
            "   .feature",
        ];
        for bad in bad_paths {
            let args = serde_json::json!({
                "file_name": bad,
                "feature_name": "Bad"
            })
            .to_string();
            assert!(
                app.execute_tool("create_feature_file", &args, "tc-bad", 0)
                    .is_err(),
                "create_feature_file should reject {bad:?}"
            );

            // Also verify direct `accept_agent_change` defense-in-depth.
            app.queue_agent_change(crate::app::AgentPendingChange {
                description: format!("create {bad}"),
                file_path: bad.to_string(),
                mutation: crate::app::AgentMutation::CreateFile {
                    file_name: bad.to_string(),
                    text: "Feature: Bad\n".to_string(),
                },
                scenario_name: "Bad".to_string(),
                test_point_ids: Vec::new(),
                tool_call_id: "tc-direct".to_string(),
                old_buffer_snapshot: String::new(),
                agent_idx: 0,
            });
            assert!(
                app.accept_agent_change().is_err(),
                "accept_agent_change should reject {bad:?}"
            );
            app.pending_agent_changes.clear();
        }

        // `generate_plan` also rejects traversal paths.
        app.generation_stage = teshi_agent::pipeline::GenerationStage::Gathering;
        let plan_json = serde_json::json!({
            "features": [{
                "file_name": "../escape.feature",
                "feature_name": "Escape",
                "scenarios": [{
                    "name": "Bad",
                    "steps": ["Given something"]
                }]
            }]
        })
        .to_string();
        assert!(
            app.execute_tool("generate_plan", &plan_json, "tc-plan", 0)
                .is_err()
        );

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), _tmp.path().join("escape_link")).unwrap();
            let args = serde_json::json!({
                "file_name": "escape_link/sub/pwn.feature",
                "feature_name": "Symlink Escape"
            })
            .to_string();
            assert!(
                app.execute_tool("create_feature_file", &args, "tc-sym", 0)
                    .is_err(),
                "symlink ancestor escaping project root must be rejected"
            );
            assert!(!outside.path().join("sub").exists());
        }
    }
}
