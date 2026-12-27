//! Lightweight Gherkin AST types and parser.
//!
//! Converts raw `.feature` file content into a structured tree: `BddProject` → `BddFeature` →
//! `BddScenario` → `BddStep`. Each node records its source `line_number` (1-based) for mapping
//! back to the editor buffer.
//!
//! Supports multi-language Gherkin keywords via `# language: xx` directive.

use std::path::PathBuf;

use crate::gherkin_lang::{GherkinLanguage, GherkinLanguages, StepKeywordType, StructuralType};

// ── AST types ────────────────────────────────────────────────────────────────

/// Root container for all loaded feature files.
#[derive(Debug, Clone)]
pub struct BddProject {
    pub root_dir: PathBuf,
    pub features: Vec<BddFeature>,
}

/// One `.feature` file parsed into structure.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BddFeature {
    pub file_path: PathBuf,
    pub name: String,
    pub language: String,
    pub tags: Vec<String>,
    pub description: Vec<String>,
    pub background: Option<BddBackground>,
    pub rules: Vec<BddRule>,
    /// Top-level scenarios (not nested under a `Rule:`).
    ///
    /// Prefer [`BddFeature::all_scenarios`] / [`BddFeature::scenario_at`] when listing or
    /// indexing scenarios for UI/run — those include Rule-nested scenarios too.
    pub scenarios: Vec<BddScenario>,
    pub line_count: usize,
}

impl BddFeature {
    /// Flat scenario list for Explore, MindMap, and runners, sorted by source
    /// `line_number` so Rule-nested and top-level scenarios stay in file order.
    ///
    /// Indexes from this list match [`Self::scenario_at`] / [`Self::scenario_count`].
    pub fn all_scenarios(&self) -> Vec<&BddScenario> {
        let mut scenarios: Vec<&BddScenario> = self
            .scenarios
            .iter()
            .chain(self.rules.iter().flat_map(|r| r.scenarios.iter()))
            .collect();
        scenarios.sort_by_key(|s| s.line_number);
        scenarios
    }

    /// Total scenarios including those nested under `Rule:` blocks.
    pub fn scenario_count(&self) -> usize {
        self.scenarios.len() + self.rules.iter().map(|r| r.scenarios.len()).sum::<usize>()
    }

    /// Lookup by flat scenario index (same order as [`Self::all_scenarios`]).
    pub fn scenario_at(&self, idx: usize) -> Option<&BddScenario> {
        self.all_scenarios().get(idx).copied()
    }

    /// Returns the enclosing `Rule:` block for a scenario, or `None` for top-level scenarios.
    pub fn rule_for_scenario(&self, scenario: &BddScenario) -> Option<&BddRule> {
        self.rules.iter().find(|rule| {
            rule.scenarios
                .iter()
                .any(|candidate| candidate.line_number == scenario.line_number)
        })
    }
}

/// `Background:` block — shared steps prepended to every scenario.
#[derive(Debug, Clone)]
pub struct BddBackground {
    pub steps: Vec<BddStep>,
    /// 1-based line number of the `Background:` keyword (parsed for fidelity; not yet consumed by UI).
    #[allow(dead_code)]
    pub line_number: usize,
}

/// A `Scenario:` or `Scenario Outline:` block.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BddScenario {
    pub name: String,
    pub tags: Vec<String>,
    pub kind: ScenarioKind,
    pub steps: Vec<BddStep>,
    pub examples: Vec<ExamplesTable>,
    /// 1-based line number of the `Scenario:` / `Scenario Outline:` keyword.
    pub line_number: usize,
}

/// A `Rule:` block that groups related scenarios.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BddRule {
    pub name: String,
    pub tags: Vec<String>,
    pub description: Vec<String>,
    pub scenarios: Vec<BddScenario>,
    pub line_number: usize,
}

/// A single step line (e.g. `Given I am on the login page`).
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BddStep {
    /// Leading keyword text as written in the source (e.g. "Given", "当", "假设").
    pub keyword: String,
    /// Normalised keyword type, independent of language.
    pub keyword_type: StepKeywordType,
    /// Body text after the keyword (trimmed of the leading space).
    pub text: String,
    /// 1-based line number.
    pub line_number: usize,
    /// Content between """...""" or ```...``` attached to this step.
    pub doc_string: Option<String>,
    /// Inline |...| data table attached to this step.
    pub data_table: Option<Vec<Vec<String>>>,
}

/// `Examples:` data table attached to a `Scenario Outline`.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ExamplesTable {
    pub tags: Vec<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// 1-based line number of the `Examples:` keyword.
    pub line_number: usize,
}

/// Distinguishes regular scenarios from outline templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScenarioKind {
    Scenario,
    ScenarioOutline,
}

// ── Parser ───────────────────────────────────────────────────────────────────

/// Parses a single `.feature` file from its raw text content.
///
/// Language is auto-detected from the `# language: xx` directive.
pub fn parse_feature(content: &str, file_path: PathBuf) -> BddFeature {
    let langs = GherkinLanguages::global();
    let code = GherkinLanguages::detect_from_content(content);
    let lang = langs.get(code);
    parse_feature_with_lang(content, file_path, lang)
}

fn parse_feature_with_lang(
    content: &str,
    file_path: PathBuf,
    lang: &GherkinLanguage,
) -> BddFeature {
    let lines: Vec<&str> = content.lines().collect();
    let line_count = lines.len();
    let mut idx = 0;

    let mut feature_name = String::new();
    let mut feature_description = Vec::new();
    let mut background: Option<BddBackground> = None;
    let mut rules: Vec<BddRule> = Vec::new();
    let mut scenarios: Vec<BddScenario> = Vec::new();

    // Collect tags before Feature:
    idx = skip_blank_and_comments(&lines, idx);
    let feature_tags = collect_tags(&lines, &mut idx);

    // Find Feature: line
    if idx < lines.len() {
        let trimmed = lines[idx].trim();
        if let Some((_kw, st)) = lang.match_structural_prefix(trimmed)
            && st == StructuralType::Feature
        {
            let after_colon = &trimmed[_kw.len()..];
            feature_name = after_colon.trim().to_string();
            idx += 1;
        }
    }

    // Feature description: free text before the first structural keyword
    while idx < lines.len() {
        let trimmed = lines[idx].trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || (!lang.is_structural(trimmed) && !trimmed.starts_with('@'))
        {
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                feature_description.push(trimmed.to_string());
            }
            idx += 1;
        } else {
            break;
        }
    }

    // Parse body: Background, Rule, Scenarios
    while idx < lines.len() {
        idx = skip_blank_and_comments(&lines, idx);
        if idx >= lines.len() {
            break;
        }

        // Collect tags for the next block
        let block_tags = collect_tags(&lines, &mut idx);
        if idx >= lines.len() {
            break;
        }

        let trimmed = lines[idx].trim();

        if let Some((_kw, st)) = lang.match_structural_prefix(trimmed)
            && st == StructuralType::Background
        {
            let bg_line = idx + 1; // 1-based
            idx += 1;
            let steps = parse_steps(&lines, &mut idx, lang);
            background = Some(BddBackground {
                steps,
                line_number: bg_line,
            });
        } else if let Some((_kw, st)) = lang.match_structural_prefix(trimmed)
            && st == StructuralType::Rule
        {
            let rule_line = idx + 1;
            let rule_indent = lines[idx].len() - lines[idx].trim().len();
            let rule_name = trimmed[_kw.len()..].trim().to_string();
            idx += 1;

            // Parse Rule description (free text until first structural keyword)
            let mut rule_description = Vec::new();
            while idx < lines.len() {
                let rtrimmed = lines[idx].trim();
                if rtrimmed.is_empty()
                    || rtrimmed.starts_with('#')
                    || (!lang.is_structural(rtrimmed) && !rtrimmed.starts_with('@'))
                {
                    if !rtrimmed.is_empty() && !rtrimmed.starts_with('#') {
                        rule_description.push(rtrimmed.to_string());
                    }
                    idx += 1;
                } else {
                    break;
                }
            }

            // Parse scenarios inside the Rule
            let mut rule_scenarios = Vec::new();
            loop {
                idx = skip_blank_and_comments(&lines, idx);
                if idx >= lines.len() {
                    break;
                }

                // Remember the tag start so a sibling Feature-level block can
                // reclaim tags that do not belong to this Rule.
                let tag_start = idx;
                let rtags = collect_tags(&lines, &mut idx);
                if idx >= lines.len() {
                    break;
                }

                let rtrimmed = lines[idx].trim();

                // Only consume scenarios indented deeper than the Rule header.
                // Revert tag consumption when the next block is a sibling.
                let line_indent = lines[idx].len() - lines[idx].trim().len();
                if line_indent <= rule_indent {
                    idx = tag_start;
                    break;
                }

                if let Some((rkw, rst)) = lang.match_structural_prefix(rtrimmed) {
                    if rst == StructuralType::ScenarioOutline {
                        let sc_line = idx + 1;
                        let sc_name = rtrimmed[rkw.len()..].trim().to_string();
                        idx += 1;
                        let steps = parse_steps(&lines, &mut idx, lang);
                        let examples = parse_examples_blocks(&lines, &mut idx, lang);
                        rule_scenarios.push(BddScenario {
                            name: sc_name,
                            tags: rtags,
                            kind: ScenarioKind::ScenarioOutline,
                            steps,
                            examples,
                            line_number: sc_line,
                        });
                        continue;
                    } else if rst == StructuralType::Scenario {
                        let sc_line = idx + 1;
                        let sc_name = rtrimmed[rkw.len()..].trim().to_string();
                        idx += 1;
                        let steps = parse_steps(&lines, &mut idx, lang);
                        let examples = parse_examples_blocks(&lines, &mut idx, lang);
                        rule_scenarios.push(BddScenario {
                            name: sc_name,
                            tags: rtags,
                            kind: ScenarioKind::Scenario,
                            steps,
                            examples,
                            line_number: sc_line,
                        });
                        continue;
                    }
                }
                // Not a scenario — stop Rule parsing
                break;
            }

            rules.push(BddRule {
                name: rule_name,
                tags: block_tags,
                description: rule_description,
                scenarios: rule_scenarios,
                line_number: rule_line,
            });
        } else if let Some((_kw, st)) = lang.match_structural_prefix(trimmed)
            && st == StructuralType::ScenarioOutline
        {
            let sc_line = idx + 1;
            let sc_name = trimmed[_kw.len()..].trim().to_string();
            idx += 1;
            let steps = parse_steps(&lines, &mut idx, lang);
            let examples = parse_examples_blocks(&lines, &mut idx, lang);
            scenarios.push(BddScenario {
                name: sc_name,
                tags: block_tags,
                kind: ScenarioKind::ScenarioOutline,
                steps,
                examples,
                line_number: sc_line,
            });
        } else if let Some((_kw, st)) = lang.match_structural_prefix(trimmed)
            && st == StructuralType::Scenario
        {
            let sc_line = idx + 1;
            let sc_name = trimmed[_kw.len()..].trim().to_string();
            idx += 1;
            let steps = parse_steps(&lines, &mut idx, lang);
            let examples = parse_examples_blocks(&lines, &mut idx, lang);
            scenarios.push(BddScenario {
                name: sc_name,
                tags: block_tags,
                kind: ScenarioKind::Scenario,
                steps,
                examples,
                line_number: sc_line,
            });
        } else {
            // Unknown line — skip to avoid infinite loop
            idx += 1;
        }
    }

    BddFeature {
        file_path,
        name: feature_name,
        language: lang.code.clone(),
        tags: feature_tags,
        description: feature_description,
        background,
        rules,
        scenarios,
        line_count,
    }
}

/// Parses a directory tree of `.feature` files into a `BddProject` (recursive scan).
pub fn parse_project(root_dir: &std::path::Path) -> BddProject {
    parse_project_with_depth(root_dir, true)
}

/// Read every Feature in a directory tree, rejecting incomplete filesystem reads.
///
/// Syntax remains permissive so unfinished Gherkin can be edited. Unlike
/// [`parse_project`], unreadable directories/files and invalid UTF-8 are errors;
/// callers preparing a replacement project must not activate a partial snapshot.
/// Directory aliases are visited once to avoid symlink cycles.
///
/// # Errors
/// Returns a filesystem error with the affected path when traversal or reading
/// fails. No partially loaded project is returned.
pub fn try_parse_project(root_dir: &std::path::Path) -> std::io::Result<BddProject> {
    try_parse_project_with_depth(root_dir, true)
}

/// Reads a complete project snapshot with the same recursion scope as the UI.
///
/// # Errors
/// Returns traversal or read failures instead of treating unreadable files as deleted.
pub fn try_parse_project_with_depth(
    root_dir: &std::path::Path,
    recursive: bool,
) -> std::io::Result<BddProject> {
    let paths = discover_feature_paths(root_dir, recursive)?;
    fn at(path: &std::path::Path, error: std::io::Error) -> std::io::Error {
        std::io::Error::new(error.kind(), format!("read {}: {error}", path.display()))
    }
    let features = paths
        .into_iter()
        .map(|path| {
            let source = std::fs::read_to_string(&path).map_err(|error| at(&path, error))?;
            Ok(parse_feature(&source, path))
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    Ok(BddProject {
        root_dir: root_dir.to_path_buf(),
        features,
    })
}

/// Discovers sorted Feature paths without reading or parsing file contents.
/// Directory aliases are visited once, and recursion follows the requested scope.
/// Dangling symlinks without a `.feature` extension are skipped.
///
/// # Errors
/// Returns traversal and metadata errors with the affected path.
pub fn discover_feature_paths(
    root_dir: &std::path::Path,
    recursive: bool,
) -> std::io::Result<Vec<PathBuf>> {
    fn at(path: &std::path::Path, error: std::io::Error) -> std::io::Error {
        std::io::Error::new(error.kind(), format!("read {}: {error}", path.display()))
    }
    fn collect(
        dir: &std::path::Path,
        recursive: bool,
        visited: &mut std::collections::HashSet<PathBuf>,
        paths: &mut Vec<PathBuf>,
    ) -> std::io::Result<()> {
        let identity = std::fs::canonicalize(dir).map_err(|error| at(dir, error))?;
        if !visited.insert(identity) {
            return Ok(());
        }
        let mut entries = std::fs::read_dir(dir)
            .map_err(|error| at(dir, error))?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|error| at(dir, error))?;
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            let path = entry.path();
            let is_feature = path.extension().is_some_and(|ext| ext == "feature");
            let metadata = match std::fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound
                        && !is_feature
                        && entry
                            .file_type()
                            .map_err(|error| at(&path, error))?
                            .is_symlink() =>
                {
                    continue;
                }
                Err(error) => return Err(at(&path, error)),
            };
            if metadata.is_dir() {
                if recursive {
                    collect(&path, recursive, visited, paths)?;
                }
            } else if is_feature {
                paths.push(path);
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    collect(
        root_dir,
        recursive,
        &mut std::collections::HashSet::new(),
        &mut paths,
    )?;
    paths.sort();
    Ok(paths)
}

/// Parses only direct `.feature` files in `root_dir` (non-recursive scan).
pub fn parse_project_shallow(root_dir: &std::path::Path) -> BddProject {
    parse_project_with_depth(root_dir, false)
}

fn parse_project_with_depth(root_dir: &std::path::Path, recursive: bool) -> BddProject {
    let mut feature_paths: Vec<PathBuf> = Vec::new();
    if recursive {
        collect_feature_files(root_dir, &mut feature_paths);
    } else {
        collect_feature_files_shallow(root_dir, &mut feature_paths);
    }
    feature_paths.sort();

    let features: Vec<BddFeature> = feature_paths
        .into_iter()
        .filter_map(|path| {
            let content = std::fs::read_to_string(&path).ok()?;
            Some(parse_feature(&content, path))
        })
        .collect();

    BddProject {
        root_dir: root_dir.to_path_buf(),
        features,
    }
}

fn collect_feature_files_shallow(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "feature") {
            out.push(path);
        }
    }
}

fn collect_feature_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_feature_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "feature") {
            out.push(path);
        }
    }
}

// ── Helper functions ─────────────────────────────────────────────────────────

fn skip_blank_and_comments(lines: &[&str], mut idx: usize) -> usize {
    while idx < lines.len() {
        let trimmed = lines[idx].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            idx += 1;
        } else {
            break;
        }
    }
    idx
}

fn collect_tags(lines: &[&str], idx: &mut usize) -> Vec<String> {
    let mut tags = Vec::new();
    while *idx < lines.len() {
        let trimmed = lines[*idx].trim();
        if trimmed.starts_with('@') {
            for token in trimmed.split_whitespace() {
                if token.starts_with('@') {
                    tags.push(token.to_string());
                }
            }
            *idx += 1;
        } else {
            break;
        }
    }
    tags
}

fn parse_steps(lines: &[&str], idx: &mut usize, lang: &GherkinLanguage) -> Vec<BddStep> {
    let mut steps = Vec::new();
    while *idx < lines.len() {
        let trimmed = lines[*idx].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            *idx += 1;
            continue;
        }
        // If we hit a structural keyword (Scenario, Rule, etc.), steps are done
        if lang.match_structural_prefix(trimmed).is_some() {
            break;
        }
        if let Some(mut step) = try_parse_step(trimmed, *idx + 1, lang) {
            *idx += 1;
            // Parse doc string / data table after this step
            let (ds, dt) = parse_step_attachment(lines, idx);
            step.doc_string = ds;
            step.data_table = dt;
            steps.push(step);
        } else {
            // Not a step, not structural — skip line (continuation, stray text, etc.)
            // Exception: break on tag lines (@xxx) — they belong to the next block
            if trimmed.starts_with('@') {
                break;
            }
            *idx += 1;
        }
    }
    steps
}

fn try_parse_step(trimmed: &str, line_number: usize, lang: &GherkinLanguage) -> Option<BddStep> {
    if let Some((matched, kw_type)) = lang.match_step_prefix(trimmed) {
        let keyword = matched.to_string();
        let rest = &trimmed[matched.len()..];
        let text = rest.trim_start_matches([' ', '\u{3000}']).to_string();
        return Some(BddStep {
            keyword,
            keyword_type: kw_type,
            text,
            line_number,
            doc_string: None,
            data_table: None,
        });
    }
    None
}

/// Parse an optional doc string or data table following a step.
/// Returns (doc_string, data_table).
fn parse_step_attachment(
    lines: &[&str],
    idx: &mut usize,
) -> (Option<String>, Option<Vec<Vec<String>>>) {
    // Skip blank lines
    while *idx < lines.len() && lines[*idx].trim().is_empty() {
        *idx += 1;
    }
    if *idx >= lines.len() {
        return (None, None);
    }

    let trimmed = lines[*idx].trim();

    // Doc string (""" or ```)
    if trimmed.starts_with("\"\"\"") || trimmed.starts_with("```") {
        let marker = &trimmed[..3];
        let mut content_lines = Vec::new();
        *idx += 1;
        while *idx < lines.len() {
            if lines[*idx].trim().starts_with(marker) {
                *idx += 1;
                return (Some(content_lines.join("\n")), None);
            }
            content_lines.push(lines[*idx].trim().to_string());
            *idx += 1;
        }
        return (Some(content_lines.join("\n")), None);
    }

    // Data table
    if trimmed.starts_with('|') {
        let mut rows = Vec::new();
        while *idx < lines.len() && lines[*idx].trim().starts_with('|') {
            rows.push(parse_table_row(lines[*idx]));
            *idx += 1;
        }
        return (None, Some(rows));
    }

    (None, None)
}

fn parse_examples_blocks(
    lines: &[&str],
    idx: &mut usize,
    lang: &GherkinLanguage,
) -> Vec<ExamplesTable> {
    let mut examples = Vec::new();
    loop {
        // Skip blanks and comments
        let saved = *idx;
        *idx = skip_blank_and_comments(lines, *idx);

        // Collect optional tags before Examples:
        let peek = *idx;
        let tags = collect_tags(lines, idx);

        if *idx >= lines.len() {
            // If we consumed tags but didn't find Examples, revert
            if !tags.is_empty() {
                *idx = peek;
            }
            break;
        }

        let trimmed = lines[*idx].trim();
        let is_examples = lang
            .match_structural_prefix(trimmed)
            .is_some_and(|(_kw, st)| st == StructuralType::Examples);

        if !is_examples {
            // Revert: these tags belong to the next scenario
            *idx = if tags.is_empty() { saved } else { peek };
            break;
        }

        let ex_line = *idx + 1;
        *idx += 1;

        // Parse table rows
        let mut headers = Vec::new();
        let mut rows = Vec::new();

        // Skip blanks
        while *idx < lines.len() && lines[*idx].trim().is_empty() {
            *idx += 1;
        }

        // Header row
        if *idx < lines.len() && lines[*idx].trim().starts_with('|') {
            headers = parse_table_row(lines[*idx]);
            *idx += 1;
        }

        // Data rows
        while *idx < lines.len() && lines[*idx].trim().starts_with('|') {
            rows.push(parse_table_row(lines[*idx]));
            *idx += 1;
        }

        examples.push(ExamplesTable {
            tags,
            headers,
            rows,
            line_number: ex_line,
        });
    }
    examples
}

fn parse_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let inner = trimmed
        .strip_prefix('|')
        .unwrap_or(trimmed)
        .strip_suffix('|')
        .unwrap_or(trimmed);
    inner
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #[test]
    fn checked_project_load_rejects_unreadable_input_without_a_partial_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let good = root.path().join("a.feature");
        std::fs::write(&good, "Feature: Editable\n  Scenario:\n").unwrap();
        assert_eq!(
            super::try_parse_project(root.path())
                .unwrap()
                .features
                .len(),
            1
        );
        let bad = root.path().join("b.feature");
        std::fs::write(&bad, [0xff, 0xfe]).unwrap();
        let error = super::try_parse_project(root.path()).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("b.feature"));
        assert!(super::try_parse_project(&root.path().join("missing")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn checked_project_load_follows_directory_aliases_without_cycles() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(nested.join("sample.feature"), "Feature: Once\n").unwrap();
        std::os::unix::fs::symlink(root.path(), nested.join("loop")).unwrap();
        assert_eq!(
            super::try_parse_project(root.path())
                .unwrap()
                .features
                .len(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn checked_discovery_skips_unrelated_dangling_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let feature = root.path().join("sample.feature");
        std::fs::write(&feature, "Feature: Sample\n").unwrap();
        std::os::unix::fs::symlink("missing", root.path().join(".steampath")).unwrap();
        assert_eq!(
            super::discover_feature_paths(root.path(), true).unwrap(),
            [feature]
        );

        std::os::unix::fs::symlink("missing", root.path().join("broken.feature")).unwrap();
        let error = super::discover_feature_paths(root.path(), true).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(error.to_string().contains("broken.feature"));
    }

    use super::*;
    use crate::gherkin_lang::StepKeywordType;

    const SAMPLE: &str = "\
@auth @smoke
Feature: User login
  As a registered user
  I want to sign in

  Background:
    Given I am on the login page

  @happy
  Scenario: Successful login
    When I enter username \"alice\"
    And I enter password \"correct\"
    Then I should see \"Welcome\"

  Scenario Outline: Failed login
    When I enter username \"<user>\"
    And I enter password \"<pass>\"
    Then I should see \"Error\"

    Examples:
      | user  | pass  |
      | bob   | wrong |
      | carol | bad   |
";

    #[test]
    fn parses_feature_name_and_tags() {
        let f = parse_feature(SAMPLE, PathBuf::from("login.feature"));
        assert_eq!(f.name, "User login");
        assert_eq!(f.tags, vec!["@auth", "@smoke"]);
    }

    #[test]
    fn parses_feature_description() {
        let f = parse_feature(SAMPLE, PathBuf::from("login.feature"));
        assert_eq!(f.description.len(), 2);
        assert!(f.description[0].contains("registered user"));
    }

    #[test]
    fn parses_background() {
        let f = parse_feature(SAMPLE, PathBuf::from("login.feature"));
        let bg = f.background.as_ref().expect("background should exist");
        assert_eq!(bg.steps.len(), 1);
        assert_eq!(bg.steps[0].keyword, "Given");
        assert_eq!(bg.steps[0].text, "I am on the login page");
    }

    #[test]
    fn parses_scenarios() {
        let f = parse_feature(SAMPLE, PathBuf::from("login.feature"));
        assert_eq!(f.scenarios.len(), 2);
        assert_eq!(f.scenarios[0].name, "Successful login");
        assert_eq!(f.scenarios[0].kind, ScenarioKind::Scenario);
        assert_eq!(f.scenarios[0].tags, vec!["@happy"]);
        assert_eq!(f.scenarios[0].steps.len(), 3);
        assert_eq!(f.scenarios[1].name, "Failed login");
        assert_eq!(f.scenarios[1].kind, ScenarioKind::ScenarioOutline);
    }

    #[test]
    fn parses_steps_with_keyword_and_body() {
        let f = parse_feature(SAMPLE, PathBuf::from("login.feature"));
        let s = &f.scenarios[0].steps[0];
        assert_eq!(s.keyword, "When");
        assert_eq!(s.text, "I enter username \"alice\"");
        assert!(s.line_number > 0);
    }

    #[test]
    fn parses_examples_table() {
        let f = parse_feature(SAMPLE, PathBuf::from("login.feature"));
        assert_eq!(f.scenarios[1].examples.len(), 1);
        let ex = &f.scenarios[1].examples[0];
        assert_eq!(ex.headers, vec!["user", "pass"]);
        assert_eq!(ex.rows.len(), 2);
        assert_eq!(ex.rows[0], vec!["bob", "wrong"]);
    }

    #[test]
    fn empty_content_produces_empty_feature() {
        let f = parse_feature("", PathBuf::from("empty.feature"));
        assert!(f.name.is_empty());
        assert!(f.scenarios.is_empty());
        assert!(f.background.is_none());
    }

    #[test]
    fn line_numbers_are_1_based() {
        let f = parse_feature(SAMPLE, PathBuf::from("login.feature"));
        assert!(f.background.as_ref().unwrap().line_number >= 1);
        for sc in &f.scenarios {
            assert!(sc.line_number >= 1);
            for step in &sc.steps {
                assert!(step.line_number >= 1);
            }
        }
    }

    #[test]
    fn parses_chinese_feature_with_keyword_types() {
        let content = "\
# language: zh-CN
功能: 登录
  场景: 成功登录
    假如 我在登录页面
    当 我输入用户名
    那么 我看到欢迎
";
        let f = parse_feature(content, PathBuf::from("login.feature"));
        assert_eq!(f.name, "登录");
        assert_eq!(f.scenarios.len(), 1);
        let s = &f.scenarios[0];
        assert_eq!(s.name, "成功登录");

        let steps = &s.steps;
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].keyword, "假如");
        assert_eq!(steps[0].keyword_type, StepKeywordType::Given);
        assert_eq!(steps[0].text, "我在登录页面");

        assert_eq!(steps[1].keyword, "当");
        assert_eq!(steps[1].keyword_type, StepKeywordType::When);
        assert_eq!(steps[1].text, "我输入用户名");

        assert_eq!(steps[2].keyword, "那么");
        assert_eq!(steps[2].keyword_type, StepKeywordType::Then);
        assert_eq!(steps[2].text, "我看到欢迎");
    }

    #[test]
    fn parses_doc_string_after_step() {
        let content = "\
Feature: Doc
  Scenario: With doc string
    Given I have a document
      \"\"\"
      some text
      across lines
      \"\"\"
";
        let f = parse_feature(content, PathBuf::from("doc.feature"));
        let step = &f.scenarios[0].steps[0];
        assert_eq!(step.doc_string.as_deref(), Some("some text\nacross lines"));
        assert!(step.data_table.is_none());
    }

    #[test]
    fn parses_data_table_after_step() {
        let content = "\
Feature: Table
  Scenario: With data table
    Given I have data
      | name | age |
      | Alice | 30 |
      | Bob   | 25 |
";
        let f = parse_feature(content, PathBuf::from("table.feature"));
        let step = &f.scenarios[0].steps[0];
        assert!(step.doc_string.is_none());
        let dt = step.data_table.as_ref().expect("data_table should exist");
        assert_eq!(dt.len(), 3);
        assert_eq!(dt[0], vec!["name", "age"]);
        assert_eq!(dt[1], vec!["Alice", "30"]);
        assert_eq!(dt[2], vec!["Bob", "25"]);
    }

    #[test]
    fn parses_doc_string_with_backtick_delimiter() {
        let content = "\
Feature: Backtick
  Scenario: With backtick doc
    Given I have code
      ```
      fn hello() {
          println!(\"hi\");
      }
      ```
";
        let f = parse_feature(content, PathBuf::from("backtick.feature"));
        let step = &f.scenarios[0].steps[0];
        assert!(step.doc_string.is_some());
        assert!(step.doc_string.as_ref().unwrap().contains("fn hello()"));
    }

    #[test]
    fn parses_rule_with_scenarios() {
        let content = "\
Feature: With Rule
  Rule: Login rules
    @rule_tag
    Scenario: Valid login
      Given I am valid
      Then I pass

    Scenario: Invalid login
      Given I am invalid
      Then I fail

  Scenario: No rule
    Given standalone
";
        let f = parse_feature(content, PathBuf::from("rule.feature"));
        assert_eq!(f.rules.len(), 1);
        let rule = &f.rules[0];
        assert_eq!(rule.name, "Login rules");
        assert_eq!(rule.scenarios.len(), 2);
        assert_eq!(rule.scenarios[0].name, "Valid login");
        assert_eq!(rule.scenarios[0].tags, vec!["@rule_tag"]);
        assert_eq!(rule.scenarios[0].steps.len(), 2);
        assert_eq!(rule.scenarios[1].name, "Invalid login");
        // Scenario after the Rule is not consumed by the Rule
        assert_eq!(f.scenarios.len(), 1);
        assert_eq!(f.scenarios[0].name, "No rule");
        // Flat index follows source line order (Rule scenarios, then top-level)
        assert_eq!(f.scenario_count(), 3);
        assert_eq!(
            f.all_scenarios()
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Valid login", "Invalid login", "No rule"]
        );
        assert_eq!(
            f.scenario_at(0).map(|s| s.name.as_str()),
            Some("Valid login")
        );
        assert_eq!(
            f.scenario_at(1).map(|s| s.name.as_str()),
            Some("Invalid login")
        );
        assert_eq!(f.scenario_at(2).map(|s| s.name.as_str()), Some("No rule"));
        assert!(f.scenario_at(3).is_none());
    }

    #[test]
    fn rule_exit_preserves_tags_for_sibling_scenario() {
        let content = "\
Feature: With Rule
  Rule: Login rules
    Scenario: Nested
      Given nested

  @sibling
  Scenario: After rule
    Given standalone
";
        let f = parse_feature(content, PathBuf::from("rule-sibling.feature"));
        assert_eq!(f.rules[0].scenarios.len(), 1);
        assert_eq!(f.scenarios.len(), 1);
        assert_eq!(f.scenarios[0].name, "After rule");
        assert_eq!(f.scenarios[0].tags, vec!["@sibling"]);
    }

    #[test]
    fn rule_only_feature_exposes_nested_scenarios_via_all_scenarios() {
        let content = "\
Feature: Rule only
  Rule: First
    Scenario: A
      Given a
  Rule: Second
    Scenario: B
      Given b
    Scenario: C
      Given c
";
        let f = parse_feature(content, PathBuf::from("rule-only.feature"));
        assert!(f.scenarios.is_empty());
        assert_eq!(f.rules.len(), 2);
        assert_eq!(f.scenario_count(), 3);
        assert_eq!(
            f.all_scenarios()
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["A", "B", "C"]
        );
    }

    #[test]
    fn parses_language_code() {
        let f = parse_feature(SAMPLE, PathBuf::from("login.feature"));
        assert_eq!(f.language, "en");

        let chinese = "\
# language: zh-CN
功能: 登录
  场景: 测试
    当 我操作
";
        let f = parse_feature(chinese, PathBuf::from("zh.feature"));
        assert_eq!(f.language, "zh-CN");
    }

    #[test]
    fn parse_project_shallow_skips_nested_features() {
        let root = std::env::temp_dir().join(format!("teshi_shallow_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sub")).expect("create subdir");
        std::fs::write(
            root.join("a.feature"),
            "Feature: A\n  Scenario: s\n    Given x",
        )
        .expect("write a.feature");
        std::fs::write(
            root.join("sub/b.feature"),
            "Feature: B\n  Scenario: s\n    Given x",
        )
        .expect("write b.feature");

        let shallow = parse_project_shallow(&root);
        assert_eq!(shallow.features.len(), 1);
        assert!(
            shallow.features[0]
                .file_path
                .file_name()
                .is_some_and(|n| n == "a.feature"),
            "shallow scan should only include top-level features"
        );

        let recursive = parse_project(&root);
        assert_eq!(recursive.features.len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }
}
