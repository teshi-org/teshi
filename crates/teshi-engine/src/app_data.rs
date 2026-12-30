//! Application data directory helpers (recent, settings, logs).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(test)]
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use teshi_core::authoring::{RequirementGroupMode, RequirementIterationFilter};

use crate::fs_util::{with_exclusive_lock, write_atomic, write_json_unlocked};
use crate::project_identity::ProjectIdentity;
use crate::ui_locale::UiLocalePreference;

const RECENT_MAX: usize = 10;
const DESKTOP_MIGRATION_MARKER: &str = ".migrated-from-teshi-desktop";
const LEGACY_DESKTOP_DIR_NAME: &str = "teshi-desktop";
const APP_DATA_DIR_NAME: &str = "teshi";

/// Environment variable that overrides the Teshi app data directory.
///
/// Tests that persist settings, recent projects, or the default requirement
/// store must set this to a temporary directory so they cannot overwrite the
/// developer's real `~/.local/share/teshi` (or equivalent) files.
pub const TESHI_APP_DATA_DIR_ENV: &str = "TESHI_APP_DATA_DIR";

/// Environment variable that overrides the requirement store root.
pub const TESHI_REQUIREMENTS_DIR_ENV: &str = "TESHI_REQUIREMENTS_DIR";

/// Directory name under app data preferred for the issues/requirements store.
pub const DEFAULT_ISSUES_STORE_DIR: &str = "issues";

/// Legacy directory name under app data used as fallback when `issues/` does not exist.
pub const DEFAULT_REQUIREMENTS_STORE_DIR: &str = "requirements";

/// Minimum window width for desktop shells.
pub const MIN_WINDOW_WIDTH: u32 = 1280;
/// Minimum window height for desktop shells.
pub const MIN_WINDOW_HEIGHT: u32 = 720;

/// Default maximum conversation cards shown per workspace group in the AI
/// sidebar before `+N more` collapses the rest.
pub const DEFAULT_AI_SIDEBAR_GROUP_LIMIT: usize = 3;

/// Preset choices cycled by the Settings panel for [`AppSettings::ai_sidebar_group_limit`].
pub const AI_SIDEBAR_GROUP_LIMIT_PRESETS: [usize; 2] = [3, 5];

/// Normalizes a configured AI sidebar group card limit so zero falls back to
/// [`DEFAULT_AI_SIDEBAR_GROUP_LIMIT`].
pub fn normalize_ai_sidebar_group_limit(limit: usize) -> usize {
    if limit == 0 {
        DEFAULT_AI_SIDEBAR_GROUP_LIMIT
    } else {
        limit
    }
}

/// Returns the next preset value in [`AI_SIDEBAR_GROUP_LIMIT_PRESETS`] for the
/// Settings picker (`3` -> `5` -> `3`). Custom non-preset values return
/// [`DEFAULT_AI_SIDEBAR_GROUP_LIMIT`].
pub fn next_ai_sidebar_group_limit(current: usize) -> usize {
    match AI_SIDEBAR_GROUP_LIMIT_PRESETS
        .iter()
        .position(|&preset| preset == current)
    {
        Some(idx) => {
            AI_SIDEBAR_GROUP_LIMIT_PRESETS[(idx + 1) % AI_SIDEBAR_GROUP_LIMIT_PRESETS.len()]
        }
        None => DEFAULT_AI_SIDEBAR_GROUP_LIMIT,
    }
}

/// Environment-mutating unit tests in this crate must share one lock.
///
/// [`TESHI_APP_DATA_DIR_ENV`] and the runtime-artifact overrides are
/// process-global; separate per-module locks still allow parallel tests to
/// restore one another's values.
#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn test_env_lock() -> MutexGuard<'static, ()> {
    TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Returns `(width, height)` only when both dimensions meet the configured minimum.
pub fn validated_window_size(width: u32, height: u32) -> Option<(u32, u32)> {
    if width >= MIN_WINDOW_WIDTH && height >= MIN_WINDOW_HEIGHT {
        Some((width, height))
    } else {
        None
    }
}

/// Persisted color theme preference for the TUI.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UiThemePreference {
    /// Follow `NO_COLOR` when set; otherwise use the default Dark theme.
    #[default]
    Auto,
    /// Default dark 24-bit palette.
    Dark,
    /// High-legibility light 24-bit palette for bright terminals.
    Light,
    /// Pure black/white high-contrast palette.
    HighContrast,
    /// Native 16-color ANSI palette inheriting the host terminal scheme.
    Ansi,
    /// Monochrome mode with all foreground/background colors cleared.
    NoColor,
}

impl UiThemePreference {
    /// Cycles through all theme preferences for the Settings picker and palette.
    pub const fn next(self) -> Self {
        match self {
            Self::Auto => Self::Dark,
            Self::Dark => Self::Light,
            Self::Light => Self::HighContrast,
            Self::HighContrast => Self::Ansi,
            Self::Ansi => Self::NoColor,
            Self::NoColor => Self::Auto,
        }
    }
}

/// Persisted UI preferences (window geometry is handled by the window-state plugin on desktop).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    /// Legacy window width migrated to the window-state plugin on first launch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_width: Option<u32>,
    /// Legacy window height migrated to the window-state plugin on first launch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_height: Option<u32>,
    pub last_project_parent: Option<String>,
    /// Requirements tab filter/group preferences keyed by store and project identity.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub requirements_views: HashMap<String, RequirementsViewPrefs>,
    /// Whether the TUI appends its extra prompt context to AI chats:
    /// the project-context system message, authoring pipeline and generation
    /// status sections, exploration guidance, ACP task instructions, and the
    /// `teshi-authoring` MCP bridge for ACP sessions.
    ///
    /// When disabled, Native chats send only the agent profile prompt and ACP
    /// sessions receive raw user messages with no `teshi-authoring` MCP server.
    /// Missing keys and the bundled default keep the context on, so an
    /// upgrade never silently changes what the agent receives.
    #[serde(default = "default_inject_prompt_sections")]
    pub inject_prompt_sections: bool,
    /// Apply the selected requirement to the other authoring views.
    #[serde(default = "default_requirement_linkage")]
    pub requirement_linkage: bool,
    /// Whether the TUI pins the Exit button to the bottom-right footer.
    ///
    /// Missing keys default to `true` so existing installs keep the button
    /// discoverable. `Ctrl+Q` and `:q` always remain active.
    #[serde(default = "default_show_exit_button")]
    pub show_exit_button: bool,
    /// TUI display language preference (`system` / `en` / `zh-CN`).
    ///
    /// Also drives which `features/<locale>/` directory opens when language
    /// subdirectories exist. Missing keys default to following the OS.
    #[serde(default)]
    pub ui_locale: UiLocalePreference,
    /// TUI color theme preference (`auto` / `dark` / `light` / `high_contrast` / `ansi` / `no_color`).
    #[serde(default)]
    pub ui_theme: UiThemePreference,
    /// Maximum conversation cards shown per workspace group in the AI sidebar
    /// before `+N more` collapses the rest.
    ///
    /// Missing keys and zero values normalize to
    /// [`DEFAULT_AI_SIDEBAR_GROUP_LIMIT`] (`3`).
    #[serde(
        default = "default_ai_sidebar_group_limit",
        deserialize_with = "deserialize_ai_sidebar_group_limit"
    )]
    pub ai_sidebar_group_limit: usize,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            window_width: None,
            window_height: None,
            last_project_parent: None,
            requirements_views: HashMap::new(),
            inject_prompt_sections: default_inject_prompt_sections(),
            requirement_linkage: default_requirement_linkage(),
            show_exit_button: default_show_exit_button(),
            ui_locale: UiLocalePreference::default(),
            ui_theme: UiThemePreference::default(),
            ai_sidebar_group_limit: default_ai_sidebar_group_limit(),
        }
    }
}

fn default_requirement_linkage() -> bool {
    true
}

fn default_show_exit_button() -> bool {
    true
}

fn default_inject_prompt_sections() -> bool {
    true
}

fn default_ai_sidebar_group_limit() -> usize {
    DEFAULT_AI_SIDEBAR_GROUP_LIMIT
}

fn deserialize_ai_sidebar_group_limit<'de, D>(
    deserializer: D,
) -> std::result::Result<usize, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = usize::deserialize(deserializer)?;
    Ok(normalize_ai_sidebar_group_limit(raw))
}

/// Persisted project-window preference for the Requirements tab.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RequirementScopePreference {
    /// Filter to the active workspace or project.
    #[default]
    Project,
    /// Show every document in the shared requirement library.
    All,
    /// Show documents with no project associations.
    Unassigned,
}

/// User-level Requirements tab view preferences for one requirement store and project.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequirementsViewPrefs {
    /// Last iteration filter applied to this store.
    #[serde(default)]
    pub filter: RequirementIterationFilter,
    /// Last grouping mode applied to this store.
    #[serde(default)]
    pub group: RequirementGroupMode,
    /// Last project/workspace scope applied to this store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<RequirementScopePreference>,
}

/// A normalized recent project and its last successful activation timestamp.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecentProjectEntry {
    /// Normalized project root.
    pub root: String,
    /// Last path component, used as the picker label.
    pub display_name: String,
    /// Unix milliseconds when the project was activated.
    pub last_opened_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct RecentFile {
    /// Legacy path-only representation. Kept for one-way migration.
    #[serde(default)]
    paths: Vec<String>,
    /// Current normalized representation.
    #[serde(default)]
    projects: Vec<RecentProjectEntry>,
}

/// Returns the Teshi app data directory.
///
/// Resolution order:
/// 1. `TESHI_APP_DATA_DIR` when set and non-empty (tests / custom installs)
/// 2. `%APPDATA%/teshi` (or XDG data-home equivalent)
///
/// When using the default path, performs a one-time copy from the legacy
/// `teshi-desktop` directory if present.
pub fn app_data_dir() -> Result<PathBuf> {
    let (dir, is_default) = resolve_app_data_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    if is_default {
        let legacy = legacy_desktop_app_data_dir()?;
        ensure_migrated_from_teshi_desktop_at(&dir, legacy.as_deref())?;
    }
    fs::create_dir_all(dir.join("logs")).ok();
    Ok(dir)
}

fn resolve_app_data_dir() -> Result<(PathBuf, bool)> {
    if let Some(override_dir) = teshi_app_data_override() {
        return Ok((override_dir, false));
    }
    Ok((default_app_data_dir()?, true))
}

fn teshi_app_data_override() -> Option<PathBuf> {
    let value = std::env::var(TESHI_APP_DATA_DIR_ENV).ok()?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// True for Cargo test binaries, false for `cargo run` and installed CLIs.
///
/// Layouts:
/// - standard Cargo: `target/<profile>/deps/<crate>-<hash>`
/// - some local/CI layouts: `target/<profile>/build/<crate>/<hash>/out/<crate>-<hash>`
///
/// [`cfg!(test)`] covers this crate's own unit tests even when `current_exe`
/// is rewritten by a runner.
fn running_from_cargo_test_binary() -> bool {
    if cfg!(test) {
        return true;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if exe.parent().is_some_and(|parent| parent.ends_with("deps")) {
        return true;
    }
    let mut saw_build = false;
    for component in exe.components() {
        let part = component.as_os_str();
        if part == "build" {
            saw_build = true;
        } else if saw_build && part == "out" {
            return true;
        }
    }
    false
}

fn deny_unisolated_test_app_data_writes() {
    if !running_from_cargo_test_binary() || teshi_app_data_override().is_some() {
        return;
    }
    panic!(
        "refusing to write app data from a Cargo test without {TESHI_APP_DATA_DIR_ENV}; \
         wrap the test with a temporary directory (with_isolated_app_data / with_app_data_dir)"
    );
}

/// Resolves the user-level issues/requirements store root.
///
/// Priority:
/// 1. `cli_override` when present and non-empty
/// 2. Non-empty `TESHI_REQUIREMENTS_DIR`
/// 3. `app_data_dir()/issues` when that directory exists
/// 4. `app_data_dir()/requirements` as fallback
///
/// The returned path is absolute when the current directory can be resolved.
/// This function does not create the directory or initialize a store index.
///
/// # Errors
///
/// Returns an error when the default app data directory cannot be resolved.
pub fn requirements_data_dir(cli_override: Option<&Path>) -> Result<PathBuf> {
    let resolved = resolve_requirements_data_dir(
        cli_override,
        std::env::var(TESHI_REQUIREMENTS_DIR_ENV).ok().as_deref(),
    )?;
    Ok(absolute_path(&resolved))
}

fn resolve_requirements_data_dir(
    cli_override: Option<&Path>,
    env_dir: Option<&str>,
) -> Result<PathBuf> {
    if let Some(path) = cli_override {
        if !path.as_os_str().is_empty() {
            return Ok(path.to_path_buf());
        }
    }
    if let Some(env) = env_dir {
        let trimmed = env.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    let app_data = app_data_dir()?;
    let issues_dir = app_data.join(DEFAULT_ISSUES_STORE_DIR);
    if issues_dir.exists() {
        return Ok(issues_dir);
    }
    Ok(app_data.join(DEFAULT_REQUIREMENTS_STORE_DIR))
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

fn default_app_data_dir() -> Result<PathBuf> {
    let base = dirs::data_dir().context("could not resolve data directory")?;
    Ok(base.join(APP_DATA_DIR_NAME))
}

fn legacy_desktop_app_data_dir() -> Result<Option<PathBuf>> {
    let base = dirs::data_dir().context("could not resolve data directory")?;
    let legacy = base.join(LEGACY_DESKTOP_DIR_NAME);
    Ok(if legacy.is_dir() { Some(legacy) } else { None })
}

/// One-time copy of legacy `teshi-desktop` app data into `new_root`.
///
/// Copies `model-profiles/`, `llm-config.json`, `settings.json`, and
/// `recent.json` when present. Never deletes the legacy directory.
///
/// The migration marker is written **only** when `legacy_root` exists and is a
/// directory. When `legacy_root` is `None` or the directory has not appeared yet,
/// the marker is withheld so a future call can migrate once the directory exists.
///
/// # Errors
///
/// Returns an error when directory or file I/O fails.
pub fn ensure_migrated_from_teshi_desktop_at(
    new_root: &Path,
    legacy_root: Option<&Path>,
) -> Result<()> {
    fs::create_dir_all(new_root).with_context(|| format!("create {}", new_root.display()))?;
    let marker = new_root.join(DESKTOP_MIGRATION_MARKER);
    if marker.exists() {
        return Ok(());
    }

    let Some(legacy) = legacy_root else {
        // No legacy path provided — withhold marker so migration runs when it appears.
        return Ok(());
    };
    if !legacy.is_dir() {
        // Legacy path not yet a directory — withhold marker.
        return Ok(());
    }

    if legacy != new_root {
        copy_if_exists(legacy, new_root, "model-profiles")?;
        copy_file_if_exists(legacy, new_root, "llm-config.json")?;
        copy_file_if_exists(legacy, new_root, "settings.json")?;
        copy_file_if_exists(legacy, new_root, "recent.json")?;
    }
    // Legacy dir exists (copy/merge completed, or same-dir intentional no-op) — mark done.
    fs::write(&marker, b"1").with_context(|| format!("write {}", marker.display()))?;
    Ok(())
}

fn copy_if_exists(src_root: &Path, dst_root: &Path, name: &str) -> Result<()> {
    let src = src_root.join(name);
    if !src.exists() {
        return Ok(());
    }
    let dst = dst_root.join(name);
    if dst.is_dir() {
        // Destination directory already exists: merge missing files from source so that
        // an empty or partially-filled directory gets completed. Files already present
        // in dst are never overwritten, preserving any data the user has set up.
        merge_dir_into(&src, &dst)?;
        return Ok(());
    }
    copy_dir_recursive(&src, &dst)
}

/// Copy files from `src` into `dst`, skipping files that already exist in `dst`.
fn merge_dir_into(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).with_context(|| format!("create {}", dst.display()))?;
    for entry in fs::read_dir(src).with_context(|| format!("read {}", src.display()))? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if file_type.is_dir() {
            merge_dir_into(&from, &to)?;
        } else if file_type.is_file() && !to.exists() {
            fs::copy(&from, &to)
                .with_context(|| format!("copy {} -> {}", from.display(), to.display()))?;
        }
    }
    Ok(())
}

fn copy_file_if_exists(src_root: &Path, dst_root: &Path, name: &str) -> Result<()> {
    let src = src_root.join(name);
    if !src.is_file() {
        return Ok(());
    }
    let dst = dst_root.join(name);
    if dst.exists() {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    fs::copy(&src, &dst).with_context(|| format!("copy {} -> {}", src.display(), dst.display()))?;
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).with_context(|| format!("create {}", dst.display()))?;
    for entry in fs::read_dir(src).with_context(|| format!("read {}", src.display()))? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if file_type.is_file() {
            fs::copy(&from, &to)
                .with_context(|| format!("copy {} -> {}", from.display(), to.display()))?;
        }
    }
    Ok(())
}

fn recent_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join("recent.json"))
}

fn settings_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join("settings.json"))
}

/// Reads the recent project list, pruning missing paths.
pub fn get_recent_projects() -> Result<Vec<String>> {
    Ok(load_recent_project_entries()?
        .into_iter()
        .map(|entry| entry.root)
        .collect())
}

/// Read normalized recent projects and attempt a locked legacy migration.
/// Missing paths are pruned from the returned view; concurrent writes are preserved.
pub fn load_recent_project_entries() -> Result<Vec<RecentProjectEntry>> {
    let path = recent_path()?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)?;
    let file: RecentFile = match serde_json::from_str(&content) {
        Ok(file) => file,
        Err(_) => {
            // A corrupt history must never make startup fail. Leave the file
            // intact so the user can recover it, and expose an empty picker.
            return Ok(Vec::new());
        }
    };
    let legacy = file.projects.is_empty() && !file.paths.is_empty();
    let mut entries = if legacy {
        file.paths
            .into_iter()
            .map(|root| RecentProjectEntry {
                display_name: Path::new(&root)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| root.clone()),
                root,
                last_opened_ms: 0,
            })
            .collect()
    } else {
        file.projects
    };
    entries = entries
        .into_iter()
        .filter_map(normalize_recent_entry)
        .collect();
    if legacy {
        let _ = migrate_recent_snapshot(&path, &content, &entries);
    }
    Ok(entries)
}

// A lookup may race another process after reading the old representation.
// Migrate only the snapshot still present when this writer owns the lock.
fn migrate_recent_snapshot(
    path: &Path,
    observed: &str,
    entries: &[RecentProjectEntry],
) -> Result<()> {
    with_exclusive_lock(path, || {
        if fs::read_to_string(path)? != observed {
            return Ok(());
        }
        write_json_unlocked(
            path,
            &RecentFile {
                paths: Vec::new(),
                projects: entries.to_vec(),
            },
        )
    })
}

fn normalize_recent_entry(entry: RecentProjectEntry) -> Option<RecentProjectEntry> {
    let identity = ProjectIdentity::new(&entry.root).ok()?;
    if !identity.root().is_dir() {
        return None;
    }
    Some(RecentProjectEntry {
        root: identity.root().to_string_lossy().into_owned(),
        display_name: identity.display_name(),
        last_opened_ms: entry.last_opened_ms,
    })
}

/// Adds a project path to the recent list (LRU, max 10).
pub fn add_recent_project(path: &Path) -> Result<Vec<String>> {
    let identity = ProjectIdentity::new(path)?;
    let root = identity.root().to_string_lossy().into_owned();
    let entry = RecentProjectEntry {
        display_name: identity.display_name(),
        root: root.clone(),
        last_opened_ms: now_millis(),
    };
    let recent = recent_path()?;
    with_exclusive_lock(&recent, || {
        let entries = if recent.exists() {
            let content = fs::read_to_string(&recent).unwrap_or_default();
            let file: RecentFile = serde_json::from_str(&content).unwrap_or_default();
            if file.projects.is_empty() {
                file.paths
                    .into_iter()
                    .map(|legacy| RecentProjectEntry {
                        display_name: Path::new(&legacy)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| legacy.clone()),
                        root: legacy,
                        last_opened_ms: 0,
                    })
                    .collect()
            } else {
                file.projects
            }
        } else {
            Vec::new()
        };
        let mut entries = entries
            .into_iter()
            .filter_map(normalize_recent_entry)
            .collect::<Vec<_>>();
        entries.retain(|existing| existing.root != root);
        entries.insert(0, entry);
        entries.truncate(RECENT_MAX);
        write_json_unlocked(
            &recent,
            &RecentFile {
                paths: Vec::new(),
                projects: entries.clone(),
            },
        )?;
        Ok(entries
            .into_iter()
            .map(|existing| existing.root)
            .collect::<Vec<_>>())
    })
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Loads settings from disk.
///
/// A missing file yields [`AppSettings::default`]. Corrupt JSON is an error so
/// callers that later persist do not overwrite a damaged file with defaults.
///
/// # Errors
///
/// Returns an error when the file cannot be read or parsed.
pub fn load_settings() -> Result<AppSettings> {
    read_settings_file(&settings_path()?)
}

fn read_settings_file(path: &Path) -> Result<AppSettings> {
    if !path.exists() {
        return Ok(AppSettings::default());
    }
    let content = fs::read_to_string(path)?;
    serde_json::from_str(&content).with_context(|| format!("parse {}", path.display()))
}

/// Persists settings to disk.
///
/// # Panics
///
/// Panics when called from a Cargo test binary without
/// [`TESHI_APP_DATA_DIR_ENV`] set, so tests cannot overwrite the developer's
/// real `settings.json`.
///
/// # Errors
///
/// Returns an error when the file cannot be serialized or written.
pub fn save_settings(settings: &AppSettings) -> Result<()> {
    deny_unisolated_test_app_data_writes();
    write_atomic(&settings_path()?, settings)
}

/// Loads settings, applies `update`, and writes the result under an exclusive lock.
///
/// Use this for read-modify-write updates so a concurrent settings change
/// cannot clobber `ui_locale` or `inject_prompt_sections`.
///
/// # Panics
///
/// Panics when called from a Cargo test binary without [`TESHI_APP_DATA_DIR_ENV`].
///
/// # Errors
///
/// Returns an error when the file cannot be read, parsed, or written.
pub fn update_settings(update: impl FnOnce(&mut AppSettings)) -> Result<()> {
    deny_unisolated_test_app_data_writes();
    let path = settings_path()?;
    with_exclusive_lock(&path, || {
        let mut settings = read_settings_file(&path)?;
        update(&mut settings);
        write_json_unlocked(&path, &settings)
    })
}

/// Updates last project parent used as Open dialog default directory.
pub fn remember_project_parent(project_root: &Path) -> Result<()> {
    let parent = project_root
        .parent()
        .map(|p| p.to_string_lossy().into_owned());
    update_settings(|settings| {
        settings.last_project_parent = parent;
    })
}

/// Default directory for the Open Project dialog.
pub fn open_dialog_default_dir() -> Option<PathBuf> {
    if let Ok(settings) = load_settings() {
        if let Some(parent) = settings.last_project_parent {
            let path = PathBuf::from(parent);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    dirs::home_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn validated_window_size_rejects_zero_and_sub_minimum() {
        assert!(validated_window_size(0, 0).is_none());
        assert!(validated_window_size(1600, 0).is_none());
        assert!(validated_window_size(0, 900).is_none());
        assert!(validated_window_size(MIN_WINDOW_WIDTH - 1, MIN_WINDOW_HEIGHT).is_none());
        assert!(validated_window_size(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT - 1).is_none());
    }

    #[test]
    fn validated_window_size_accepts_minimum_and_above() {
        assert_eq!(
            validated_window_size(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT),
            Some((MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT))
        );
        assert_eq!(validated_window_size(1920, 1080), Some((1920, 1080)));
    }

    #[test]
    fn test_migrate_from_teshi_desktop_copies_profiles_once() {
        let tmp = TempDir::new().unwrap();
        let legacy = tmp.path().join("teshi-desktop");
        let neu = tmp.path().join("teshi");
        let profiles = legacy.join("model-profiles");
        fs::create_dir_all(&profiles).unwrap();
        fs::write(
            profiles.join("abc.json"),
            r#"{"id":"abc","name":"Desktop","provider":"openai","model_id":"gpt-4o","api_key":"sk-desk"}"#,
        )
        .unwrap();
        fs::write(
            legacy.join("settings.json"),
            r#"{"last_project_parent":"/x"}"#,
        )
        .unwrap();

        ensure_migrated_from_teshi_desktop_at(&neu, Some(&legacy)).unwrap();
        assert!(neu.join("model-profiles/abc.json").is_file());
        assert!(neu.join("settings.json").is_file());
        assert!(neu.join(DESKTOP_MIGRATION_MARKER).is_file());

        // Second run must not duplicate or error.
        fs::write(
            profiles.join("extra.json"),
            r#"{"id":"extra","name":"Later","provider":"openai","model_id":"x","api_key":""}"#,
        )
        .unwrap();
        ensure_migrated_from_teshi_desktop_at(&neu, Some(&legacy)).unwrap();
        assert!(!neu.join("model-profiles/extra.json").exists());
    }

    #[test]
    fn test_migrate_merges_missing_profiles_when_dst_dir_exists() {
        // When dst model-profiles/ already has some profiles, legacy profiles that are
        // missing from dst must be merged in (not skipped). Existing dst files are kept.
        let tmp = TempDir::new().unwrap();
        let legacy = tmp.path().join("teshi-desktop");
        let neu = tmp.path().join("teshi");
        fs::create_dir_all(legacy.join("model-profiles")).unwrap();
        fs::write(
            legacy.join("model-profiles/old.json"),
            r#"{"id":"old","name":"Old","provider":"openai","model_id":"a","api_key":"k"}"#,
        )
        .unwrap();
        // dst already has a different profile.
        fs::create_dir_all(neu.join("model-profiles")).unwrap();
        fs::write(
            neu.join("model-profiles/keep.json"),
            r#"{"id":"keep","name":"Keep","provider":"openai","model_id":"b","api_key":"k2"}"#,
        )
        .unwrap();

        ensure_migrated_from_teshi_desktop_at(&neu, Some(&legacy)).unwrap();
        // Existing profile must be preserved.
        assert!(neu.join("model-profiles/keep.json").is_file());
        // Missing legacy profile must be merged in.
        assert!(neu.join("model-profiles/old.json").is_file());
        assert!(neu.join(DESKTOP_MIGRATION_MARKER).is_file());
    }

    #[test]
    fn test_migrate_copies_into_empty_dst_profiles_dir() {
        // An empty dst model-profiles/ must receive all legacy profiles.
        let tmp = TempDir::new().unwrap();
        let legacy = tmp.path().join("teshi-desktop");
        let neu = tmp.path().join("teshi");
        fs::create_dir_all(legacy.join("model-profiles")).unwrap();
        fs::write(
            legacy.join("model-profiles/abc.json"),
            r#"{"id":"abc","name":"Leg","provider":"openai","model_id":"gpt-4o","api_key":"sk-l"}"#,
        )
        .unwrap();
        // Empty dst dir exists.
        fs::create_dir_all(neu.join("model-profiles")).unwrap();

        ensure_migrated_from_teshi_desktop_at(&neu, Some(&legacy)).unwrap();
        assert!(
            neu.join("model-profiles/abc.json").is_file(),
            "empty dst must receive legacy profiles"
        );
        assert!(neu.join(DESKTOP_MIGRATION_MARKER).is_file());
    }

    #[test]
    fn test_no_desktop_marker_when_legacy_is_none() {
        // When no legacy path is provided the marker must NOT be written so a future
        // call can still migrate when the directory appears.
        let tmp = TempDir::new().unwrap();
        let neu = tmp.path().join("teshi");

        ensure_migrated_from_teshi_desktop_at(&neu, None).unwrap();
        assert!(
            !neu.join(DESKTOP_MIGRATION_MARKER).exists(),
            "marker must not be written when legacy_root is None"
        );

        // Once the legacy dir appears the migration should complete.
        let legacy = tmp.path().join("teshi-desktop");
        fs::create_dir_all(legacy.join("model-profiles")).unwrap();
        fs::write(
            legacy.join("model-profiles/late.json"),
            r#"{"id":"late","name":"Late","provider":"openai","model_id":"gpt-4o","api_key":"sk-l"}"#,
        )
        .unwrap();
        ensure_migrated_from_teshi_desktop_at(&neu, Some(&legacy)).unwrap();
        assert!(
            neu.join(DESKTOP_MIGRATION_MARKER).exists(),
            "marker must be written after legacy dir appears"
        );
        assert!(neu.join("model-profiles/late.json").is_file());
    }

    #[test]
    fn test_no_desktop_marker_when_legacy_path_not_a_dir() {
        // A path that is not a directory must also withhold the marker.
        let tmp = TempDir::new().unwrap();
        let neu = tmp.path().join("teshi");
        let legacy = tmp.path().join("teshi-desktop");
        // legacy exists as a file, not a dir.
        fs::write(&legacy, b"not-a-dir").unwrap();

        ensure_migrated_from_teshi_desktop_at(&neu, Some(&legacy)).unwrap();
        assert!(
            !neu.join(DESKTOP_MIGRATION_MARKER).exists(),
            "marker must not be written when legacy path is not a directory"
        );
    }

    fn with_isolated_env<T>(f: impl FnOnce() -> T) -> T {
        let _guard = test_env_lock();
        let prev_app = std::env::var("TESHI_APP_DATA_DIR").ok();
        let prev_req = std::env::var(TESHI_REQUIREMENTS_DIR_ENV).ok();
        let result = f();
        match prev_app {
            Some(value) => unsafe { std::env::set_var("TESHI_APP_DATA_DIR", value) },
            None => unsafe { std::env::remove_var("TESHI_APP_DATA_DIR") },
        }
        match prev_req {
            Some(value) => unsafe { std::env::set_var(TESHI_REQUIREMENTS_DIR_ENV, value) },
            None => unsafe { std::env::remove_var(TESHI_REQUIREMENTS_DIR_ENV) },
        }
        result
    }

    #[test]
    fn requirements_dir_defaults_under_app_data() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            unsafe {
                std::env::set_var("TESHI_APP_DATA_DIR", tmp.path());
                std::env::remove_var(TESHI_REQUIREMENTS_DIR_ENV);
            }
            let resolved = requirements_data_dir(None).unwrap();
            assert_eq!(resolved, tmp.path().join(DEFAULT_REQUIREMENTS_STORE_DIR));
        });
    }

    #[test]
    fn teshi_requirements_dir_overrides_app_data() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let custom = tmp.path().join("custom-reqs");
            unsafe {
                std::env::set_var("TESHI_APP_DATA_DIR", tmp.path().join("app"));
                std::env::set_var(TESHI_REQUIREMENTS_DIR_ENV, &custom);
            }
            let resolved = requirements_data_dir(None).unwrap();
            assert_eq!(resolved, custom);
        });
    }

    #[test]
    fn empty_teshi_requirements_dir_falls_back_to_app_data() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            unsafe {
                std::env::set_var("TESHI_APP_DATA_DIR", tmp.path());
                std::env::set_var(TESHI_REQUIREMENTS_DIR_ENV, "   ");
            }
            let resolved = requirements_data_dir(None).unwrap();
            assert_eq!(resolved, tmp.path().join(DEFAULT_REQUIREMENTS_STORE_DIR));
        });
    }

    #[test]
    fn cli_override_wins_over_env() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let env_dir = tmp.path().join("from-env");
            let cli_dir = tmp.path().join("from-cli");
            unsafe {
                std::env::set_var("TESHI_APP_DATA_DIR", tmp.path().join("app"));
                std::env::set_var(TESHI_REQUIREMENTS_DIR_ENV, &env_dir);
            }
            let resolved = requirements_data_dir(Some(&cli_dir)).unwrap();
            assert_eq!(resolved, cli_dir);
        });
    }

    #[test]
    fn teshi_app_data_dir_changes_default_requirements_root() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("custom-app");
            unsafe {
                std::env::set_var("TESHI_APP_DATA_DIR", &app);
                std::env::remove_var(TESHI_REQUIREMENTS_DIR_ENV);
            }
            let resolved = requirements_data_dir(None).unwrap();
            assert_eq!(resolved, app.join(DEFAULT_REQUIREMENTS_STORE_DIR));
        });
    }

    #[test]
    fn issues_dir_takes_priority_and_falls_back_to_requirements_when_absent() {
        let tmp = TempDir::new().unwrap();
        with_isolated_env(|| {
            let app = tmp.path().join("app");
            let req_dir = app.join(DEFAULT_REQUIREMENTS_STORE_DIR);
            let issues_dir = app.join(DEFAULT_ISSUES_STORE_DIR);
            fs::create_dir_all(&req_dir).unwrap();
            unsafe {
                std::env::set_var("TESHI_APP_DATA_DIR", &app);
                std::env::remove_var(TESHI_REQUIREMENTS_DIR_ENV);
            }

            // Without issues/, fall back to requirements/.
            assert_eq!(requirements_data_dir(None).unwrap(), req_dir);

            // Once issues/ exists, it takes precedence over requirements/.
            fs::create_dir_all(&issues_dir).unwrap();
            assert_eq!(requirements_data_dir(None).unwrap(), issues_dir);

            // Explicit overrides still beat app_data/issues.
            let custom = tmp.path().join("explicit-store");
            unsafe {
                std::env::set_var(TESHI_REQUIREMENTS_DIR_ENV, &custom);
            }
            assert_eq!(requirements_data_dir(None).unwrap(), custom);
        });
    }

    #[test]
    fn recent_projects_migrate_legacy_paths_and_keep_picker_metadata() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            let first = tmp.path().join("first");
            fs::create_dir_all(&first).unwrap();
            unsafe { std::env::set_var("TESHI_APP_DATA_DIR", &app) };
            fs::create_dir_all(&app).unwrap();
            fs::write(
                app.join("recent.json"),
                serde_json::json!({"paths": [first.to_string_lossy()]}).to_string(),
            )
            .unwrap();

            let migrated = load_recent_project_entries().unwrap();
            assert_eq!(migrated.len(), 1);
            assert_eq!(migrated[0].root, first.to_string_lossy());
            let persisted_migration: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(app.join("recent.json")).unwrap())
                    .unwrap();
            assert!(persisted_migration["projects"].is_array());
            assert!(persisted_migration["paths"].as_array().unwrap().is_empty());

            let second = tmp.path().join("second");
            fs::create_dir_all(&second).unwrap();
            let roots = add_recent_project(&second).unwrap();
            assert_eq!(roots[0], second.to_string_lossy());
            let persisted: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(app.join("recent.json")).unwrap())
                    .unwrap();
            assert!(persisted.get("projects").is_some());
            assert!(persisted.get("paths").is_some());
        });
    }

    #[test]
    fn corrupt_recent_history_is_ignored_without_startup_failure() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            unsafe { std::env::set_var("TESHI_APP_DATA_DIR", &app) };
            fs::create_dir_all(&app).unwrap();
            fs::write(app.join("recent.json"), b"{not-json").unwrap();
            assert!(load_recent_project_entries().unwrap().is_empty());
            assert_eq!(
                fs::read_to_string(app.join("recent.json")).unwrap(),
                "{not-json"
            );
        });
    }

    #[test]
    fn recent_projects_deduplicate_aliases_and_bound_history() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            unsafe { std::env::set_var("TESHI_APP_DATA_DIR", &app) };
            let project = tmp.path().join("project");
            fs::create_dir_all(&project).unwrap();
            let alias = project.join(".");
            add_recent_project(&project).unwrap();
            add_recent_project(&alias).unwrap();
            assert_eq!(get_recent_projects().unwrap().len(), 1);

            for index in 0..(RECENT_MAX + 2) {
                fs::create_dir_all(tmp.path().join(format!("project-{index}"))).unwrap();
                add_recent_project(&tmp.path().join(format!("project-{index}"))).unwrap();
            }
            assert_eq!(get_recent_projects().unwrap().len(), RECENT_MAX);
        });
    }
    #[test]
    fn recent_migration_preserves_a_newer_concurrent_history() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("recent.json");
        let observed = r#"{"paths":["project-a"]}"#;
        let newer = r#"{"projects":[{"root":"project-b","display_name":"B","last_opened_ms":7}]}"#;
        fs::write(&path, newer).unwrap();
        migrate_recent_snapshot(&path, observed, &[]).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), newer);
        fs::write(&path, observed).unwrap();
        migrate_recent_snapshot(&path, observed, &[]).unwrap();
        let migrated: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(migrated["projects"], serde_json::json!([]));
        assert_eq!(migrated["paths"], serde_json::json!([]));
    }

    #[test]
    fn settings_default_keeps_prompt_sections_enabled() {
        assert!(AppSettings::default().inject_prompt_sections);
        assert_eq!(AppSettings::default().ui_locale, UiLocalePreference::System);
        assert_eq!(
            AppSettings::default().ai_sidebar_group_limit,
            DEFAULT_AI_SIDEBAR_GROUP_LIMIT
        );
    }

    #[test]
    fn settings_without_the_key_keep_prompt_sections_enabled() {
        // Older settings.json files predate the switch; they must not silently
        // disable the sections.
        let settings: AppSettings =
            serde_json::from_str(r#"{"last_project_parent":"C:/work"}"#).unwrap();
        assert!(settings.inject_prompt_sections);
        assert_eq!(settings.ui_locale, UiLocalePreference::System);
        assert_eq!(
            settings.ai_sidebar_group_limit,
            DEFAULT_AI_SIDEBAR_GROUP_LIMIT
        );
    }

    #[test]
    fn ai_sidebar_group_limit_normalizes_zero_cycles_and_round_trips() {
        let zero: AppSettings = serde_json::from_str(r#"{"ai_sidebar_group_limit":0}"#).unwrap();
        assert_eq!(zero.ai_sidebar_group_limit, DEFAULT_AI_SIDEBAR_GROUP_LIMIT);
        assert_eq!(next_ai_sidebar_group_limit(3), 5);
        assert_eq!(next_ai_sidebar_group_limit(5), 3);
        assert_eq!(
            next_ai_sidebar_group_limit(8),
            DEFAULT_AI_SIDEBAR_GROUP_LIMIT
        );

        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            unsafe { std::env::set_var("TESHI_APP_DATA_DIR", &app) };
            fs::create_dir_all(&app).unwrap();

            assert_eq!(
                load_settings().unwrap().ai_sidebar_group_limit,
                DEFAULT_AI_SIDEBAR_GROUP_LIMIT
            );

            let mut settings = load_settings().unwrap();
            settings.ai_sidebar_group_limit = 5;
            save_settings(&settings).unwrap();
            assert_eq!(load_settings().unwrap().ai_sidebar_group_limit, 5);

            // Unrelated load-modify-save writes preserve the group limit.
            let project = tmp.path().join("project");
            fs::create_dir_all(&project).unwrap();
            remember_project_parent(&project).unwrap();
            assert_eq!(load_settings().unwrap().ai_sidebar_group_limit, 5);
        });
    }

    #[test]
    fn ui_locale_round_trips_through_settings() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            unsafe { std::env::set_var("TESHI_APP_DATA_DIR", &app) };
            fs::create_dir_all(&app).unwrap();

            let mut settings = load_settings().unwrap();
            settings.ui_locale = UiLocalePreference::ZhCn;
            save_settings(&settings).unwrap();
            assert_eq!(load_settings().unwrap().ui_locale, UiLocalePreference::ZhCn);

            // Unrelated writes preserve the locale preference.
            let project = tmp.path().join("project");
            fs::create_dir_all(&project).unwrap();
            remember_project_parent(&project).unwrap();
            assert_eq!(load_settings().unwrap().ui_locale, UiLocalePreference::ZhCn);
        });
    }

    #[test]
    fn prompt_section_setting_round_trips_and_survives_other_writes() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            unsafe { std::env::set_var("TESHI_APP_DATA_DIR", &app) };
            fs::create_dir_all(&app).unwrap();

            // No file yet: the bundled default applies.
            assert!(load_settings().unwrap().inject_prompt_sections);

            let mut settings = load_settings().unwrap();
            settings.inject_prompt_sections = false;
            save_settings(&settings).unwrap();
            assert!(!load_settings().unwrap().inject_prompt_sections);

            // An unrelated load-modify-save write preserves the switch.
            let project = tmp.path().join("project");
            fs::create_dir_all(&project).unwrap();
            remember_project_parent(&project).unwrap();
            assert!(!load_settings().unwrap().inject_prompt_sections);
        });
    }

    #[test]
    fn show_exit_button_setting_round_trips_and_defaults_on() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            unsafe { std::env::set_var(TESHI_APP_DATA_DIR_ENV, &app) };
            fs::create_dir_all(&app).unwrap();

            // Missing file defaults to showing the exit button.
            assert!(load_settings().unwrap().show_exit_button);

            // Older settings files without the key also default to true.
            fs::write(app.join("settings.json"), r#"{"ui_locale":"en"}"#).unwrap();
            assert!(load_settings().unwrap().show_exit_button);

            let mut settings = load_settings().unwrap();
            settings.show_exit_button = false;
            save_settings(&settings).unwrap();
            assert!(!load_settings().unwrap().show_exit_button);

            // An unrelated load-modify-save write preserves the switch.
            let project = tmp.path().join("project");
            fs::create_dir_all(&project).unwrap();
            remember_project_parent(&project).unwrap();
            assert!(!load_settings().unwrap().show_exit_button);
        });
    }

    #[test]
    fn corrupt_settings_are_an_error_not_silent_defaults() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            unsafe { std::env::set_var(TESHI_APP_DATA_DIR_ENV, &app) };
            fs::create_dir_all(&app).unwrap();
            fs::write(app.join("settings.json"), b"{not-json").unwrap();
            assert!(load_settings().is_err());
            assert_eq!(
                fs::read_to_string(app.join("settings.json")).unwrap(),
                "{not-json"
            );
        });
    }

    #[test]
    fn save_settings_refuses_the_real_user_directory_under_cargo_test() {
        with_isolated_env(|| {
            unsafe { std::env::remove_var(TESHI_APP_DATA_DIR_ENV) };
            let panicked = std::panic::catch_unwind(|| {
                save_settings(&AppSettings::default()).expect("should not reach I/O");
            });
            assert!(
                panicked.is_err(),
                "Cargo tests must not write ~/.local/share/teshi/settings.json"
            );
        });
    }

    #[test]
    fn update_settings_preserves_locale_across_unrelated_writes() {
        with_isolated_env(|| {
            let tmp = TempDir::new().unwrap();
            let app = tmp.path().join("app");
            unsafe { std::env::set_var(TESHI_APP_DATA_DIR_ENV, &app) };
            fs::create_dir_all(&app).unwrap();

            update_settings(|settings| {
                settings.ui_locale = UiLocalePreference::ZhCn;
                settings.inject_prompt_sections = false;
            })
            .unwrap();

            let project = tmp.path().join("project");
            fs::create_dir_all(&project).unwrap();
            remember_project_parent(&project).unwrap();

            let loaded = load_settings().unwrap();
            assert_eq!(loaded.ui_locale, UiLocalePreference::ZhCn);
            assert!(!loaded.inject_prompt_sections);
        });
    }
}
