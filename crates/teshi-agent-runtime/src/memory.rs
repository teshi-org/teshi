//! User-owned profile and project index. The writer never runs on the daemon tick.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc,
};
use teshi_agent::definition::{MemoryConfig, PersistentMemoryBackend};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Project {
    pub alias: String,
    pub path: PathBuf,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub agent: Option<String>,
}

pub struct Memory {
    config: MemoryConfig,
    writer: mpsc::Sender<(PathBuf, String)>,
}

impl Memory {
    pub fn open(root: PathBuf) -> Self {
        let (writer, rx) = mpsc::channel::<(PathBuf, String)>();
        let config = MemoryConfig {
            persistent: Some(PersistentMemoryBackend::File {
                path: root.join("profile.md"),
            }),
        };
        std::thread::spawn(move || {
            for (path, line) in rx {
                if let Err(e) = append(&path, &line) {
                    tracing::warn!(error=%e,"could not save assistant memory");
                }
            }
        });
        Self { config, writer }
    }
    fn profile_path(&self) -> &Path {
        let Some(PersistentMemoryBackend::File { path }) = &self.config.persistent else {
            unreachable!()
        };
        path
    }
    fn root(&self) -> &Path {
        self.profile_path().parent().unwrap()
    }
    pub fn initialize(&self) -> std::io::Result<()> {
        fs::create_dir_all(self.root().join("episodes"))?;
        for (name, header) in [
            ("profile.md", "# Personal preferences"),
            (
                "projects.md",
                "# Projects · one JSON record per bullet, latest path wins",
            ),
        ] {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.root().join(name))
            {
                Ok(mut f) => writeln!(f, "{header}")?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    pub fn profile(&self) -> String {
        fs::read_to_string(self.profile_path())
            .unwrap_or_default()
            .lines()
            .filter(|s| !s.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
            .chars()
            .take(3000)
            .collect()
    }
    pub fn projects(&self) -> Vec<Project> {
        let mut projects = Vec::<Project>::new();
        for line in fs::read_to_string(self.root().join("projects.md"))
            .unwrap_or_default()
            .lines()
        {
            if let Some(row) = line.strip_prefix("- ")
                && let Ok(p) = serde_json::from_str::<Project>(row)
                && p.path.is_absolute()
                && !p.alias.is_empty()
            {
                projects.retain(|old| old.path != p.path);
                projects.push(p);
            }
        }
        projects
    }
    pub fn remember_project(&self, p: &Project) {
        if let Ok(row) = serde_json::to_string(p) {
            self.write("projects.md", format!("- {row}"))
        }
    }
    pub fn episode(&self, date: &str, project: &Path, summary: &str) {
        if date.len() == 10 && date.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            self.write(
                &format!("episodes/{date}.md"),
                format!(
                    "- {}",
                    serde_json::json!({"project":project,"summary":summary})
                ),
            );
        }
    }
    pub fn recall(&self, project: &Path, query: &str) -> String {
        let mut files = fs::read_dir(self.root().join("episodes"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|v| v == "md"))
            .collect::<Vec<_>>();
        files.sort();
        let mut hits = vec![];
        for file in files.iter().rev().take(30) {
            for line in fs::read_to_string(file).unwrap_or_default().lines().rev() {
                if let Some(row) = line.strip_prefix("- ")
                    && let Ok(v) = serde_json::from_str::<serde_json::Value>(row)
                    && v["project"]
                        .as_str()
                        .is_some_and(|s| Path::new(s) == project)
                    && let Some(s) = v["summary"].as_str()
                    && (query.is_empty()
                        || query
                            .split_whitespace()
                            .any(|word| s.to_lowercase().contains(&word.to_lowercase())))
                {
                    hits.push(s.chars().take(400).collect::<String>());
                    if hits.len() == 3 {
                        return hits.join("\n");
                    }
                }
            }
        }
        hits.join("\n")
    }
    pub fn write(&self, name: &str, line: String) {
        if Path::new(name)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            let _ = self.writer.send((self.root().join(name), line));
        }
    }
    pub fn timeline(&self) -> Vec<serde_json::Value> {
        let mut lines = fs::read_to_string(self.root().join("timeline.jsonl"))
            .unwrap_or_default()
            .lines()
            .rev()
            .filter_map(|s| serde_json::from_str(s).ok())
            .take(300)
            .collect::<Vec<_>>();
        lines.reverse();
        lines
    }
}
fn append(path: &Path, line: &str) -> std::io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)?;
    writeln!(file, "{line}")
}
