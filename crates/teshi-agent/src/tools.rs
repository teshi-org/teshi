//! Tool definitions registered with the LLM for function calling.
//!
//! Each tool is described by its name, natural-language description, and JSON Schema
//! parameters. The full list is returned by [`get_tools`] and passed to the LLM at
//! chat-request time.

use teshi_core::llm::ToolDefinition;

/// Returns all tool definitions (unfiltered).
fn get_all_tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "get_project_info".into(),
            description: "Get basic information about the current project, including \
                          the project directory path, number of feature files, \
                          and counts of scenarios and steps."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
        ToolDefinition {
            name: "get_workspace_info".into(),
            description: "Describe the Teshi workspace that owns the current agent \
                          directory: its name, which member directory is active, sibling \
                          members with their branches, reference directories (available or \
                          MISSING), the shared state directory, and the shared build \
                          directory. Use it before assuming other checkouts exist. Reports \
                          that the directory belongs to no workspace when none is registered."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
        ToolDefinition {
            name: "highlight_mindmap_nodes".into(),
            description: "Highlight MindMap tree nodes whose step text matches a \
                          condition. Use this to visually mark nodes for the user. \
                          Multiple calls stack; new rules replace previous ones."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "match_condition": {
                        "type": "object",
                        "description": "Condition for matching nodes",
                        "properties": {
                            "type": {
                                "type": "string",
                                "enum": ["step_contains"],
                                "description": "Match type: 'step_contains' matches nodes whose label contains the given text (case-insensitive)"
                            },
                            "text": {
                                "type": "string",
                                "description": "Substring to match in node labels"
                            }
                        },
                        "required": ["type", "text"]
                    },
                    "color": {
                        "type": "string",
                        "enum": ["red", "green", "yellow", "blue", "magenta", "cyan", "white"],
                        "description": "Color to highlight matching nodes"
                    }
                },
                "required": ["match_condition", "color"]
            }),
        },
        ToolDefinition {
            name: "apply_mindmap_filter".into(),
            description: "Filter the MindMap tree to show only nodes whose label \
                          contains a substring (plus their ancestors to preserve \
                          tree structure). Use 'clear' as filter_type to remove \
                          the active filter."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "filter_type": {
                        "type": "string",
                        "enum": ["name_contains", "clear"],
                        "description": "Filter type: 'name_contains' for substring match, 'clear' to remove the filter"
                    },
                    "value": {
                        "type": "string",
                        "description": "Substring to match (ignored when filter_type is 'clear')"
                    }
                },
                "required": ["filter_type"]
            }),
        },
        ToolDefinition {
            name: "get_feature_content".into(),
            description: "Return the full parsed content of a specific .feature file: \
                          feature name, description, background steps, all scenarios \
                          with their steps and line numbers. Use this before inserting \
                          or editing scenarios to understand the current file structure."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Path to the target .feature file (e.g. 'features/login.feature')"
                    }
                },
                "required": ["file_path"]
            }),
        },
        ToolDefinition {
            name: "insert_scenario".into(),
            description: "Insert a new Scenario or Scenario Outline into a specified \
                          feature file. Automatically uses the target file's `# language:` \
                          dialect keywords (e.g. Scenario/Scenario Outline/Examples or \
                          场景/场景大纲/例子). Supports Examples tables via \
                          examples_headers/examples_rows or examples. The change is staged \
                          in the editor buffer and requires user confirmation before being \
                          applied."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Path to the target .feature file (e.g. 'features/login.feature')"
                    },
                    "scenario_name": {
                        "type": "string",
                        "description": "The name/title of the Scenario (e.g. 'Account locked after 3 failed attempts')"
                    },
                    "is_outline": {
                        "type": "boolean",
                        "description": "Optional: set true for a Scenario Outline (inferred automatically when examples are provided)"
                    },
                    "steps": {
                        "type": "array",
                        "description": "Ordered step lines matching the target file's language (e.g. ['Given a registered user', 'When ...', 'Then ...'] or ['假如 ...', '当 ...', '那么 ...'])",
                        "items": {
                            "type": "string"
                        }
                    },
                    "examples_headers": {
                        "type": "array",
                        "description": "Optional column headers for an Examples table on a Scenario Outline",
                        "items": {
                            "type": "string"
                        }
                    },
                    "examples_rows": {
                        "type": "array",
                        "description": "Optional data rows for the Examples table (each row is an array of cell strings matching examples_headers)",
                        "items": {
                            "type": "array",
                            "items": {
                                "type": "string"
                            }
                        }
                    },
                    "examples": {
                        "type": "array",
                        "description": "Optional list of Examples tables for a Scenario Outline (alternative to examples_headers/examples_rows when multiple or tagged Examples tables are needed)",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tags": {
                                    "type": "array",
                                    "items": { "type": "string" }
                                },
                                "headers": {
                                    "type": "array",
                                    "items": { "type": "string" }
                                },
                                "rows": {
                                    "type": "array",
                                    "items": {
                                        "type": "array",
                                        "items": { "type": "string" }
                                    }
                                }
                            },
                            "required": ["headers", "rows"]
                        }
                    },
                    "insert_after_line": {
                        "type": "integer",
                        "description": "1-based line number after which to insert the scenario (omit to append at end of file)"
                    },
                    "tags": {
                        "type": "array",
                        "description": "Optional tags for the scenario (e.g. ['@smoke', '@security'])",
                        "items": {
                            "type": "string"
                        }
                    },
                    "test_point_ids": {
                        "type": "array",
                        "description": "Approved test-point IDs this scenario realizes; encoded as @teshi-tp:<id> tags. Required under Strict review, optional (empty) under Direct no-review.",
                        "items": {
                            "type": "string"
                        }
                    }
                },
                "required": ["file_path", "scenario_name", "steps"]
            }),
        },
        ToolDefinition {
            name: "update_step".into(),
            description: "Update the text body of a specific step within a named \
                          scenario. Finds the scenario by name, locates the step \
                          by 0-based index, and replaces its body text while \
                          preserving the keyword and indentation. The change is \
                          staged and requires user confirmation before being applied."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Path to the target .feature file (e.g. 'features/login.feature')"
                    },
                    "scenario_name": {
                        "type": "string",
                        "description": "Exact name of the Scenario containing the step to update"
                    },
                    "step_index": {
                        "type": "integer",
                        "description": "0-based index of the step within the scenario (0 = first step)"
                    },
                    "new_text": {
                        "type": "string",
                        "description": "New body text for the step (without the keyword, e.g. 'I am on the home page')"
                    }
                },
                "required": ["file_path", "scenario_name", "step_index", "new_text"]
            }),
        },
        ToolDefinition {
            name: "create_feature_file".into(),
            description: "Create a new .feature file with `# language: <code>`, localized \
                          Feature/Background keywords, optional description, tags, and \
                          background steps. The file is created relative to the project \
                          root directory. The change requires user confirmation before \
                          being applied."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "file_name": {
                        "type": "string",
                        "description": "Name or relative path of the new feature file (must end with .feature, e.g. 'authentication.feature')"
                    },
                    "feature_name": {
                        "type": "string",
                        "description": "The name/title of the Feature (e.g. 'User Authentication')"
                    },
                    "language": {
                        "type": "string",
                        "description": "Optional Gherkin language code (e.g. 'en', 'zh-CN', 'zh-TW', 'ja', 'fr'). Writes `# language: <code>` and localized Feature/Background keywords. Inferred from plan, sibling features, path, or background_steps when omitted."
                    },
                    "description": {
                        "type": "array",
                        "description": "Optional description lines for the feature",
                        "items": { "type": "string" }
                    },
                    "tags": {
                        "type": "array",
                        "description": "Optional tags for the feature (e.g. ['@smoke', '@auth'])",
                        "items": { "type": "string" }
                    },
                    "background_steps": {
                        "type": "array",
                        "description": "Optional background steps (e.g. ['Given a registered user'] or ['假如 ...'])",
                        "items": { "type": "string" }
                    }
                },
                "required": ["file_name", "feature_name"]
            }),
        },
        ToolDefinition {
            name: "delete_scenario".into(),
            description: "Delete a scenario (or scenario outline) from a feature file by name. \
                          The change is staged and requires user confirmation before being applied."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Path to the target .feature file (e.g. 'features/login.feature')"
                    },
                    "scenario_name": {
                        "type": "string",
                        "description": "Exact name of the Scenario to delete"
                    }
                },
                "required": ["file_path", "scenario_name"]
            }),
        },
        ToolDefinition {
            name: "rename_scenario".into(),
            description: "Rename a scenario in a feature file. The change is staged and \
                          requires user confirmation before being applied."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Path to the target .feature file (e.g. 'features/login.feature')"
                    },
                    "scenario_name": {
                        "type": "string",
                        "description": "Current exact name of the Scenario to rename"
                    },
                    "new_name": {
                        "type": "string",
                        "description": "New name for the scenario"
                    }
                },
                "required": ["file_path", "scenario_name", "new_name"]
            }),
        },
        ToolDefinition {
            name: "reorder_steps".into(),
            description: "Reorder the steps within a scenario. Provide the new order as \
                          a list of 0-based step indices. The change is staged and requires \
                          user confirmation before being applied."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Path to the target .feature file (e.g. 'features/login.feature')"
                    },
                    "scenario_name": {
                        "type": "string",
                        "description": "Exact name of the Scenario whose steps to reorder"
                    },
                    "step_order": {
                        "type": "array",
                        "description": "New order of steps as 0-based indices (must be a permutation of 0..N-1)",
                        "items": { "type": "integer" }
                    }
                },
                "required": ["file_path", "scenario_name", "step_order"]
            }),
        },
        ToolDefinition {
            name: "search_features".into(),
            description: "Search across all feature files for scenarios matching optional \
                          filters: tag, step content, or scenario name. At least one filter \
                          must be provided. Returns matching scenarios with file path, line \
                          number, name, and step count."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "tag": {
                        "type": "string",
                        "description": "Filter: match scenarios that have this tag (e.g. '@smoke')"
                    },
                    "step_contains": {
                        "type": "string",
                        "description": "Filter: match scenarios that contain a step whose text includes this substring"
                    },
                    "scenario_name_contains": {
                        "type": "string",
                        "description": "Filter: match scenarios whose name includes this substring (case-insensitive)"
                    }
                },
                "required": []
            }),
        },
        ToolDefinition {
            name: "run_tests".into(),
            description: "Run the external test runner for scenarios in the project. \
                          Optionally filter by feature file path or scenario name. \
                          Returns a summary with passed/failed/skipped counts and details."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "feature_path": {
                        "type": "string",
                        "description": "Optional: only run scenarios from this .feature file"
                    },
                    "scenario_name": {
                        "type": "string",
                        "description": "Optional: only run scenarios with this exact name"
                    }
                },
                "required": []
            }),
        },
        ToolDefinition {
            name: "list_requirement_documents".into(),
            description: "List requirement documents in the active generation source scope \
                          from the current local user-level requirement store. Returns id, \
                          title, relative path, iteration, and revision. Call this instead of \
                          assuming the prompt contains every document. Free-text conversation \
                          is not a requirement-library source."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
        ToolDefinition {
            name: "read_requirement_document".into(),
            description: "Read one requirement document from the current local store when it \
                          belongs to the active generation source scope. Provide document_id \
                          (and optional store_id). Returns Markdown body and the current revision."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "document_id": {
                        "type": "string",
                        "description": "Stable requirement document ID from the current store index"
                    },
                    "store_id": {
                        "type": "string",
                        "description": "Optional store identity; must match the active scope when provided"
                    }
                },
                "required": ["document_id"]
            }),
        },
        ToolDefinition {
            name: "submit_requirements".into(),
            description: "Submit gathered requirements for a new feature and advance to the \
                          next phase (test-point proposal under the Strict review policy, or \
                          Scenario Planning under the Direct no-review policy). Provide \
                          source_refs for persisted requirement documents/ranges in the active \
                          store/iteration scope and/or scenario_descriptions for pasted \
                          conversational text. Conversational text is not a requirement-library \
                          source. Call this after gathering enough information. The system fills \
                          store_id and document_revision."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "feature_name": {
                        "type": "string",
                        "description": "Name of the feature (e.g. 'User Authentication')"
                    },
                    "description": {
                        "type": "string",
                        "description": "Optional description/user story for the feature"
                    },
                    "scenario_descriptions": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Compatibility: free-text verification intents from pasted conversational input"
                    },
                    "source_refs": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "document_id": {
                                    "type": "string",
                                    "description": "Stable requirement document ID from the current store index"
                                },
                                "store_id": {
                                    "type": "string",
                                    "description": "Optional store identity; must match the active generation scope"
                                },
                                "range": {
                                    "type": "object",
                                    "properties": {
                                        "start": { "type": "integer", "description": "Unicode scalar start offset" },
                                        "end": { "type": "integer", "description": "Unicode scalar end offset (exclusive)" }
                                    },
                                    "required": ["start", "end"],
                                    "description": "Optional character range; omit for whole-document source"
                                }
                            },
                            "required": ["document_id"]
                        },
                        "description": "Persisted requirement document/range identities used as generation sources"
                    },
                    "tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional tags for the feature (e.g. ['@auth', '@smoke'])"
                    }
                },
                "required": ["feature_name"]
            }),
        },
        ToolDefinition {
            name: "propose_test_points".into(),
            description: "Record concise heuristic test points in the Test Points MindMap \
                          from submitted requirements. Test points are ready immediately with no \
                          human-approval pause; follow directly with generate_plan or \
                          create_feature_file/insert_scenario. Do not include Given/When/Then steps."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "test_points": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": {
                                    "type": "string",
                                    "description": "Optional stable ID; generated when omitted"
                                },
                                "title": {
                                    "type": "string",
                                    "description": "Concise single-line test point title"
                                },
                                "objective": {
                                    "type": "string",
                                    "description": "Optional brief heuristic note"
                                },
                                "preconditions": { "type": "string" },
                                "expected_outcomes": { "type": "string" },
                                "hierarchy_path": {
                                    "type": "array",
                                    "items": { "type": "string" },
                                    "description": "Non-empty business hierarchy segments"
                                },
                                "requirement_links": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "document_id": { "type": "string" },
                                            "store_id": {
                                                "type": "string",
                                                "description": "Optional; must match the active generation scope"
                                            },
                                            "document_revision": { "type": "string" },
                                            "position": {
                                                "type": "object",
                                                "properties": {
                                                    "start": { "type": "integer" },
                                                    "end": { "type": "integer" }
                                                },
                                                "required": ["start", "end"]
                                            },
                                            "quote": {
                                                "type": "object",
                                                "properties": {
                                                    "quote": { "type": "string" },
                                                    "prefix": { "type": "string" },
                                                    "suffix": { "type": "string" }
                                                },
                                                "required": ["quote"]
                                            }
                                        },
                                        "required": ["document_id"]
                                    }
                                }
                            },
                            "required": ["title", "hierarchy_path"]
                        }
                    }
                },
                "required": ["test_points"]
            }),
        },
        ToolDefinition {
            name: "generate_plan".into(),
            description: "Submit a scenario plan and advance to Feature Writing. Scenarios may \
                          optionally reference test-point IDs via test_point_ids for MindMap \
                          coverage linking; do not fabricate nonexistent IDs."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "features": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "file_name": { "type": "string", "description": "Feature file name (must end with .feature)" },
                                "feature_name": { "type": "string", "description": "The feature title" },
                                "language": { "type": "string", "description": "Optional Gherkin language code (e.g. 'en', 'zh-CN')" },
                                "tags": { "type": "array", "items": { "type": "string" }, "description": "Feature-level tags" },
                                "background_steps": { "type": "array", "items": { "type": "string" }, "description": "Optional background steps" },
                                "scenarios": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "is_outline": { "type": "boolean", "description": "True for Scenario Outline" },
                                            "name": { "type": "string" },
                                            "tags": { "type": "array", "items": { "type": "string" } },
                                            "steps": { "type": "array", "items": { "type": "string" } },
                                            "examples_headers": { "type": "array", "items": { "type": "string" } },
                                            "examples_rows": {
                                                "type": "array",
                                                "items": { "type": "array", "items": { "type": "string" } }
                                            },
                                            "test_point_ids": {
                                                "type": "array",
                                                "items": { "type": "string" },
                                                "description": "Approved test-point IDs this scenario realizes; may be empty or omitted under the Direct no-review policy"
                                            }
                                        },
                                        "required": ["name", "steps"]
                                    }
                                }
                            },
                            "required": ["file_name", "feature_name", "scenarios"]
                        }
                    }
                },
                "required": ["features"]
            }),
        },
        ToolDefinition {
            name: "validate_feature".into(),
            description: "Validate one or all feature files for Gherkin best practices. \
                          Checks: Given/When/Then ordering, missing Examples tables, \
                          duplicate scenario names, step count warnings."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "file_path": {
                        "type": "string",
                        "description": "Optional: validate only this file (e.g. 'login.feature'). If omitted, validates all files."
                    }
                },
                "required": []
            }),
        },
        // ── Browser agent exploration tools ──
        ToolDefinition {
            name: "observe_page".into(),
            description: "Capture the current browser viewport as a visual observation. The image is provided to the model in a separate user message; use structured browser tools for actions.".into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
        ToolDefinition {
            name: "browser_snapshot".into(),
            description: "Get a structured snapshot of the current browser page, \
                          listing all interactive elements with their teshi-id ref, \
                          role, accessible name, and element type. Use this before \
                          taking any action to understand the current page state."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
        ToolDefinition {
            name: "browser_click".into(),
            description: "Click an interactive element identified by its teshi-id ref. \
                          Use browser_snapshot first to discover available refs. \
                          Returns success or an error if the ref is not found."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "ref": {
                        "type": "string",
                        "description": "The teshi-id ref of the element to click (e.g. 'e15')"
                    }
                },
                "required": ["ref"]
            }),
        },
        ToolDefinition {
            name: "browser_type".into(),
            description: "Type text into an input element identified by its teshi-id ref. \
                          The element must be an input, textarea, or contenteditable element. \
                          Use browser_snapshot first to discover the correct ref."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "ref": {
                        "type": "string",
                        "description": "The teshi-id ref of the input element (e.g. 'e22')"
                    },
                    "text": {
                        "type": "string",
                        "description": "The text to type into the element"
                    }
                },
                "required": ["ref", "text"]
            }),
        },
        ToolDefinition {
            name: "browser_assert".into(),
            description: "Assert a condition on the current browser page. \
                          Supported types: 'text_visible' checks if a text substring \
                          is visible on the page; 'url_match' checks if the current URL \
                          matches a regex pattern. Returns success or failure with details."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "condition_type": {
                        "type": "string",
                        "enum": ["text_visible", "url_match"],
                        "description": "Type of assertion: 'text_visible' checks page text, 'url_match' checks URL regex"
                    },
                    "value": {
                        "type": "string",
                        "description": "The text substring to find (for text_visible) or regex pattern (for url_match)"
                    }
                },
                "required": ["condition_type", "value"]
            }),
        },
        ToolDefinition {
            name: "browser_go_back".into(),
            description: "Navigate the browser back one page in history. \
                          Use this if the agent navigated to an unexpected page \
                          or needs to return to a previous state."
                .into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
    ]
}

/// Returns tool definitions for the LLM, optionally filtered by `allowed` list.
///
/// When `allowed` is `None` or empty, all tools are returned.
pub fn get_tools(allowed: Option<&[String]>) -> Vec<ToolDefinition> {
    let all = get_all_tools();
    match allowed {
        Some(list) if !list.is_empty() => {
            all.into_iter().filter(|t| list.contains(&t.name)).collect()
        }
        _ => all,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_all_tools_contains_browser_tools() {
        let tools = get_all_tools();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"browser_snapshot"));
        assert!(names.contains(&"observe_page"));
        assert!(names.contains(&"browser_click"));
        assert!(names.contains(&"browser_type"));
        assert!(names.contains(&"browser_assert"));
        assert!(names.contains(&"browser_go_back"));
    }

    #[test]
    fn workspace_info_tool_takes_no_arguments() {
        let tools = get_all_tools();
        let tool = tools
            .iter()
            .find(|tool| tool.name == "get_workspace_info")
            .expect("workspace tool");

        assert!(
            tool.parameters["properties"]
                .as_object()
                .unwrap()
                .is_empty()
        );
        assert!(tool.parameters["required"].as_array().unwrap().is_empty());
    }

    #[test]
    fn test_browser_click_schema_has_ref_required() {
        let tools = get_all_tools();
        let click = tools.iter().find(|t| t.name == "browser_click").unwrap();
        let params = click.parameters.as_object().unwrap();
        let required = params["required"].as_array().unwrap();
        assert!(
            required.iter().any(|v| v == "ref"),
            "browser_click should require 'ref'"
        );
        assert_eq!(params["type"], "object");
    }

    #[test]
    fn test_browser_type_schema_has_ref_and_text_required() {
        let tools = get_all_tools();
        let type_tool = tools.iter().find(|t| t.name == "browser_type").unwrap();
        let params = type_tool.parameters.as_object().unwrap();
        let required: Vec<&str> = params["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(required.contains(&"ref"));
        assert!(required.contains(&"text"));
    }

    #[test]
    fn test_browser_assert_schema_has_enum() {
        let tools = get_all_tools();
        let assert_tool = tools.iter().find(|t| t.name == "browser_assert").unwrap();
        let params = assert_tool.parameters.as_object().unwrap();
        let condition_type = &params["properties"]["condition_type"];
        let enum_values: Vec<&str> = condition_type["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(enum_values.contains(&"text_visible"));
        assert!(enum_values.contains(&"url_match"));
    }

    #[test]
    fn test_get_tools_filters_by_name() {
        let allowed = vec!["browser_snapshot".to_string(), "browser_click".to_string()];
        let filtered = get_tools(Some(&allowed));
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].name, "browser_snapshot");
        assert_eq!(filtered[1].name, "browser_click");
    }

    #[test]
    fn test_get_tools_empty_allowed_returns_all() {
        let all = get_all_tools();
        let empty: Vec<String> = vec![];
        let result = get_tools(Some(&empty));
        assert_eq!(result.len(), all.len());
    }

    #[test]
    fn test_get_tools_none_returns_all() {
        let all = get_all_tools();
        let result = get_tools(None);
        assert_eq!(result.len(), all.len());
    }

    #[test]
    fn test_browser_snapshot_has_no_required_params() {
        let tools = get_all_tools();
        let snap = tools.iter().find(|t| t.name == "browser_snapshot").unwrap();
        let params = snap.parameters.as_object().unwrap();
        let required = params["required"].as_array().unwrap();
        assert!(required.is_empty());
    }

    #[test]
    fn test_browser_go_back_has_no_required_params() {
        let tools = get_all_tools();
        let go_back = tools.iter().find(|t| t.name == "browser_go_back").unwrap();
        let params = go_back.parameters.as_object().unwrap();
        let required = params["required"].as_array().unwrap();
        assert!(required.is_empty());
    }

    #[test]
    fn test_all_tools_have_valid_json_schema() {
        let tools = get_all_tools();
        for tool in &tools {
            let params = tool
                .parameters
                .as_object()
                .unwrap_or_else(|| panic!("tool '{}' parameters must be an object", tool.name));
            assert_eq!(
                params["type"], "object",
                "tool '{}' schema must have type 'object'",
                tool.name
            );
            assert!(
                params.contains_key("properties"),
                "tool '{}' schema must have properties",
                tool.name
            );
            assert!(
                params.contains_key("required"),
                "tool '{}' schema must have required",
                tool.name
            );
        }
    }

    #[test]
    fn test_propose_test_points_schema_requires_test_points() {
        let tools = get_all_tools();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"submit_requirements"));
        assert!(names.contains(&"list_requirement_documents"));
        assert!(names.contains(&"read_requirement_document"));
        let propose = tools
            .iter()
            .find(|t| t.name == "propose_test_points")
            .unwrap();
        let required = propose.parameters["required"].as_array().unwrap();
        assert!(required.iter().any(|v| v == "test_points"));
    }

    #[test]
    fn test_generate_plan_allows_omitting_test_point_ids_in_direct_mode() {
        let tools = get_all_tools();
        let plan = tools.iter().find(|t| t.name == "generate_plan").unwrap();
        let scenario =
            &plan.parameters["properties"]["features"]["items"]["properties"]["scenarios"]["items"];
        // test_point_ids stays a documented property...
        assert!(scenario["properties"]["test_point_ids"].is_object());
        // ...but is no longer required, so Direct (no-review) plans may omit it.
        let scenario_required = scenario["required"].as_array().unwrap();
        assert!(!scenario_required.iter().any(|v| v == "test_point_ids"));
        assert!(scenario_required.iter().any(|v| v == "name"));
        assert!(scenario_required.iter().any(|v| v == "steps"));
    }

    #[test]
    fn test_submit_requirements_allows_source_refs() {
        let tools = get_all_tools();
        let submit = tools
            .iter()
            .find(|t| t.name == "submit_requirements")
            .unwrap();
        let props = submit.parameters["properties"].as_object().unwrap();
        assert!(props.contains_key("source_refs"));
        let required = submit.parameters["required"].as_array().unwrap();
        assert!(required.iter().any(|v| v == "feature_name"));
        assert!(!required.iter().any(|v| v == "scenario_descriptions"));
    }

    #[test]
    fn test_create_feature_file_and_insert_scenario_schemas_support_language_and_examples() {
        let tools = get_all_tools();
        let create = tools
            .iter()
            .find(|t| t.name == "create_feature_file")
            .unwrap();
        let create_props = create.parameters["properties"].as_object().unwrap();
        assert!(create_props.contains_key("language"));

        let insert = tools.iter().find(|t| t.name == "insert_scenario").unwrap();
        let insert_props = insert.parameters["properties"].as_object().unwrap();
        assert!(insert_props.contains_key("is_outline"));
        assert!(insert_props.contains_key("examples_headers"));
        assert!(insert_props.contains_key("examples_rows"));
        assert!(insert_props.contains_key("examples"));

        let plan = tools.iter().find(|t| t.name == "generate_plan").unwrap();
        let feature_props = plan.parameters["properties"]["features"]["items"]["properties"]
            .as_object()
            .unwrap();
        assert!(feature_props.contains_key("language"));
    }
}
