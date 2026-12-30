//! Project-scoped AI composer prompt history.
//!
//! Entries are appended when a prompt is sent, stored as JSONL under the app
//! data directory, and used for Up/Down recall and Ctrl+R search. Consecutive
//! duplicates are skipped. Newest entries are last in memory and first in
//! search results.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use teshi_engine::{ProjectIdentity, app_data_dir};

/// Soft cap on retained prompts per project.
const MAX_ENTRIES: usize = 500;
// Amortize compaction across sends while keeping the recall window fixed.
const COMPACT_AT: usize = MAX_ENTRIES * 2;

/// One sent composer prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptEntry {
    /// Exact draft that was sent (placeholders already expanded).
    pub text: String,
}

/// In-memory MRU list backed by a per-project JSONL file.
#[derive(Debug, Clone, Default)]
pub struct PromptHistory {
    /// Oldest → newest.
    entries: Vec<PromptEntry>,
    path: Option<PathBuf>,
    disk_entries: usize,
}

impl PromptHistory {
    /// Loads history for `project_root`, creating the store directory as needed.
    ///
    /// # Errors
    /// Returns I/O errors when the app data directory or history file cannot be
    /// created or read.
    pub fn load_for_project(project_root: &Path) -> std::io::Result<Self> {
        let path = history_path(project_root)?;
        let mut history = Self {
            entries: Vec::new(),
            path: Some(path.clone()),
            disk_entries: 0,
        };
        if path.exists() {
            let file = File::open(&path)?;
            for line in BufReader::new(file).lines() {
                let line = line?;
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(entry) = serde_json::from_str::<PromptEntry>(trimmed)
                    && !entry.text.is_empty()
                {
                    history.disk_entries += 1;
                    history.push_entry(entry);
                }
            }
        }
        Ok(history)
    }

    /// Empty history with no backing file (tests / missing app data).
    pub fn empty() -> Self {
        Self::default()
    }

    /// Newest-last slice of persisted entries (used by tests).
    #[cfg(test)]
    pub fn prompts(&self) -> &[PromptEntry] {
        &self.entries
    }

    /// Newest-first texts matching `query` (case-insensitive substring).
    ///
    /// An empty query returns every entry.
    pub fn search(&self, query: &str) -> Vec<String> {
        let needle = query.trim().to_lowercase();
        self.entries
            .iter()
            .rev()
            .filter(|entry| needle.is_empty() || entry.text.to_lowercase().contains(&needle))
            .map(|entry| entry.text.clone())
            .collect()
    }

    /// Appends a sent prompt when it is non-empty and not a consecutive duplicate.
    ///
    /// # Errors
    /// Returns I/O errors when the history file cannot be written.
    pub fn record(&mut self, text: &str) -> std::io::Result<()> {
        let trimmed = text.trim_end();
        if trimmed.is_empty() {
            return Ok(());
        }
        if self
            .entries
            .last()
            .is_some_and(|entry| entry.text == trimmed)
        {
            return Ok(());
        }
        let entry = PromptEntry {
            text: trimmed.to_string(),
        };
        if let Some(path) = &self.path {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut line = serde_json::to_vec(&entry).map_err(json_io_error)?;
            line.push(b'\n');
            let mut file = OpenOptions::new().create(true).append(true).open(path)?;
            file.write_all(&line)?;
            self.disk_entries += 1;
        }
        self.push_entry(entry);
        if self.disk_entries >= COMPACT_AT {
            self.compact()?;
        }
        Ok(())
    }

    fn push_entry(&mut self, entry: PromptEntry) {
        self.entries.push(entry);
        if self.entries.len() > MAX_ENTRIES {
            self.entries.remove(0);
        }
    }

    fn compact(&mut self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let parent = path.parent().expect("history path has a parent");
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        {
            let mut writer = BufWriter::new(temporary.as_file_mut());
            for entry in &self.entries {
                serde_json::to_writer(&mut writer, entry).map_err(json_io_error)?;
                writer.write_all(b"\n")?;
            }
            writer.flush()?;
        }
        temporary.persist(path)?;
        self.disk_entries = self.entries.len();
        Ok(())
    }
}

fn history_path(project_root: &Path) -> std::io::Result<PathBuf> {
    let dir = app_data_dir()
        .map_err(|err| std::io::Error::other(err.to_string()))?
        .join("prompt_history");
    Ok(dir.join(format!("{}.jsonl", project_key(project_root))))
}

fn project_key(project_root: &Path) -> String {
    let identity = ProjectIdentity::from_root(project_root);
    let mut hasher = DefaultHasher::new();
    identity.root().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn json_io_error(err: serde_json::Error) -> std::io::Error {
    std::io::Error::other(err)
}

/// Newest-first texts from an oldest-first prompt list matching `query`
/// (case-insensitive substring).
///
/// An empty query returns every entry in newest-first order.
pub fn filter_prompts(prompts: &[String], query: &str) -> Vec<String> {
    let needle = query.trim().to_lowercase();
    prompts
        .iter()
        .rev()
        .filter(|text| needle.is_empty() || text.to_lowercase().contains(&needle))
        .cloned()
        .collect()
}

/// Scope searched by the live Ctrl+R prompt-history overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistorySearchScope {
    /// Only prompts sent in the active conversation (default).
    #[default]
    Session,
    /// Persisted prompts across all conversations in the project.
    All,
}

impl HistorySearchScope {
    /// Toggles between the active session and project-wide history.
    pub const fn toggle(self) -> Self {
        match self {
            Self::Session => Self::All,
            Self::All => Self::Session,
        }
    }
}

/// Live Ctrl+R search overlay state.
#[derive(Debug, Clone)]
pub struct HistorySearchState {
    /// Filter typed into the search field.
    pub query: String,
    /// Index into the filtered list (newest-first).
    pub selection: usize,
    /// Active search scope (defaults to the current session).
    pub scope: HistorySearchScope,
    /// Composer draft restored when search is cancelled.
    pub saved: crate::chat_state::DraftSnapshot,
}

impl HistorySearchState {
    /// Opens search scoped to the current session while remembering the draft
    /// that Esc should restore.
    pub fn open(saved: crate::chat_state::DraftSnapshot) -> Self {
        Self {
            query: String::new(),
            selection: 0,
            scope: HistorySearchScope::Session,
            saved,
        }
    }
}

/// Modal draft editor opened with Ctrl+O.
#[derive(Debug, Clone)]
pub struct ComposerEditorState {
    /// Editable copy of the composer draft.
    pub draft: crate::composer::Composer,
    /// The folded paste this editor was opened on, if any: saving writes its
    /// text back behind that label instead of the whole draft.
    pub paste: Option<usize>,
    /// Initial text snapshot when the editor opened, used to detect unsaved edits.
    pub initial_text: String,
    /// Set after the first dismiss press on a dirty draft; a second dismiss closes.
    pub confirm_discard: bool,
    /// Verbatim folded-paste payloads expanded when opening the full draft editor,
    /// so unchanged blocks re-fold back to `[Pasted text #N]` on save.
    pub preserved_pastes: Vec<String>,
}

impl ComposerEditorState {
    /// Snapshots draft `text` and `cursor`, remembering folded paste bodies so
    /// unmodified pastes can be re-folded when applying.
    pub fn open_with_pastes(text: &str, cursor: usize, preserved_pastes: Vec<String>) -> Self {
        Self::buffer(text, cursor, None, preserved_pastes)
    }

    /// Opens the text behind folded paste `number`, titled by its label.
    pub fn open_paste(number: usize, text: &str) -> Self {
        Self::buffer(text, 0, Some(number), Vec::new())
    }

    /// Whether the editor buffer has been modified since opening.
    pub fn is_dirty(&self) -> bool {
        self.draft.text() != self.initial_text
    }

    fn buffer(
        text: &str,
        cursor: usize,
        paste: Option<usize>,
        preserved_pastes: Vec<String>,
    ) -> Self {
        let mut draft = crate::composer::Composer::default();
        draft.set_text(text.to_string());
        draft.set_cursor(cursor);
        Self {
            draft,
            paste,
            initial_text: text.to_string(),
            confirm_discard: false,
            preserved_pastes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_skips_empty_and_consecutive_duplicates() {
        let mut history = PromptHistory::empty();
        history.record("").unwrap();
        history.record("one").unwrap();
        history.record("one").unwrap();
        history.record("two").unwrap();
        assert_eq!(
            history
                .prompts()
                .iter()
                .map(|entry| entry.text.as_str())
                .collect::<Vec<_>>(),
            ["one", "two"]
        );
    }

    #[test]
    fn search_is_newest_first_and_case_insensitive() {
        let mut history = PromptHistory::empty();
        history.record("Alpha").unwrap();
        history.record("beta").unwrap();
        history.record("Alphabet").unwrap();
        assert_eq!(history.search("alp"), ["Alphabet", "Alpha"]);
        assert_eq!(history.search(""), ["Alphabet", "beta", "Alpha"]);
    }

    #[test]
    fn history_compacts_in_batches_and_keeps_latest_prompts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.jsonl");
        let mut history = PromptHistory {
            path: Some(path.clone()),
            ..PromptHistory::default()
        };
        for index in 0..COMPACT_AT - 1 {
            history.record(&format!("prompt {index}")).unwrap();
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap().lines().count(),
            COMPACT_AT - 1
        );
        assert_eq!(history.prompts().len(), MAX_ENTRIES);

        history.record("latest").unwrap();
        let entries: Vec<PromptEntry> = fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(entries, history.prompts());
        assert_eq!(
            entries.first().unwrap().text,
            format!("prompt {MAX_ENTRIES}")
        );
        assert_eq!(entries.last().unwrap().text, "latest");
    }

    #[test]
    fn load_and_record_round_trip_on_disk() {
        struct Restore(Option<std::ffi::OsString>);
        impl Drop for Restore {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(value) => unsafe { std::env::set_var("TESHI_APP_DATA_DIR", value) },
                    None => unsafe { std::env::remove_var("TESHI_APP_DATA_DIR") },
                }
            }
        }
        let _guard = crate::authoring_tab::tests::APP_DATA_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let _restore = Restore(std::env::var_os("TESHI_APP_DATA_DIR"));
        unsafe {
            std::env::set_var("TESHI_APP_DATA_DIR", dir.path());
        }
        let project = dir.path().join("proj");
        fs::create_dir_all(&project).unwrap();

        let mut history = PromptHistory::load_for_project(&project).unwrap();
        history.record("hello\nworld").unwrap();
        history.record("next").unwrap();

        let reloaded = PromptHistory::load_for_project(&project).unwrap();
        assert_eq!(
            reloaded
                .prompts()
                .iter()
                .map(|entry| entry.text.as_str())
                .collect::<Vec<_>>(),
            ["hello\nworld", "next"]
        );
    }
}
