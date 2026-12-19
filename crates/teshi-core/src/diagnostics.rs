//! Local, metadata-only timelines shared by the native Teshi processes.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const FILE_LIMIT: u64 = 5 * 1024 * 1024;
const GENERATIONS: usize = 3;

/// An opaque, copyable correlation identifier. The wire format is 16 hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(u64);

impl Id {
    /// Generate a local correlation ID independently of process or session.
    pub fn generate() -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let mut bytes = [0; 8];
        if getrandom::fill(&mut bytes).is_ok() {
            return Self(u64::from_ne_bytes(bytes));
        }
        Self(
            (chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default() as u64)
                ^ (u64::from(std::process::id()) << 32)
                ^ SEQUENCE.fetch_add(1, Ordering::Relaxed),
        )
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl From<Id> for String {
    fn from(id: Id) -> Self {
        id.to_string()
    }
}

impl TryFrom<String> for Id {
    type Error = &'static str;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        if id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return u64::from_str_radix(&id, 16)
                .map(Self)
                .map_err(|_| "invalid diagnostic ID");
        }
        Err("expected a 16-digit hexadecimal diagnostic ID")
    }
}

/// Surface that initiated an operation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry {
    /// Terminal UI attached to the daemon.
    Tui,
    /// Browser assistant.
    Web,
    /// Terminal UI running its own backend.
    Standalone,
    /// Local command line.
    Cli,
    /// Daemon-initiated work or an older client.
    Daemon,
}

/// Context carried with a command or an ACP worker payload across boundaries.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Operation {
    /// Identifier surfaced to the user.
    pub operation_id: Id,
    /// Originating surface.
    pub entry: Entry,
    /// Turn identity, where applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<Id>,
}

thread_local! {
    static SYNC_OPERATION: RefCell<Option<Operation>> = const { RefCell::new(None) };
}
tokio::task_local! {
    static ASYNC_OPERATION: Operation;
}

impl Operation {
    /// Begin a new diagnostic operation, optionally expecting an agent turn.
    pub fn new(entry: Entry, turn: bool) -> Self {
        Self::with_id(Id::generate(), entry, turn)
    }

    /// Use an already assigned ID received at an ingress boundary.
    pub fn with_id(operation_id: Id, entry: Entry, turn: bool) -> Self {
        Self {
            operation_id,
            entry,
            turn_id: turn.then(Id::generate),
        }
    }

    /// Return the context of the current synchronous call or asynchronous task.
    pub fn current() -> Option<Self> {
        SYNC_OPERATION
            .with_borrow(|value| *value)
            .or_else(|| ASYNC_OPERATION.try_with(|value| *value).ok())
    }

    /// Make the operation available to a synchronous call chain.
    pub fn enter<T>(self, call: impl FnOnce() -> T) -> T {
        struct Restore(Option<Operation>);
        impl Drop for Restore {
            fn drop(&mut self) {
                SYNC_OPERATION.set(self.0);
            }
        }
        let _restore = Restore(SYNC_OPERATION.replace(Some(self)));
        call()
    }

    /// Make the operation available while polling a future.
    pub async fn scope<T>(self, future: impl Future<Output = T>) -> T {
        ASYNC_OPERATION.scope(self, future).await
    }

    /// Record approved diagnostic fields. Callers supply bounded metadata only.
    pub fn record(
        self,
        component: &'static str,
        stage: &'static str,
        outcome: &'static str,
        fields: Value,
    ) {
        let mut event = json!({
            "ts": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
            "operation_id": self.operation_id,
            "entry": self.entry,
            "component": component,
            "build_version": crate::version::version_display(),
            "stage": stage,
            "outcome": outcome,
            "process_id": std::process::id(),
        });
        if let Some(turn_id) = self.turn_id {
            event["turn_id"] = json!(turn_id);
        }
        const FIELDS: &[&str] = &[
            "error_code",
            "duration_ms",
            "provider_id",
            "agent_version",
            "pid",
            "conn_id",
            "exit_code",
            "protocol_version",
            "capabilities",
            "rpc_method",
            "rpc_id",
            "jsonrpc_error_code",
            "timeout_stage",
            "first_output_ms",
            "stop_reason",
            "stderr_tail",
            "attachment_id",
            "attachment_ids",
            "source",
            "detected_formats",
            "chosen_branch",
            "attachment_count",
            "mime",
            "bytes",
            "width",
            "height",
            "acp_image_cap",
            "event",
            "trigger_reason",
            "from_branch",
            "to_branch",
            "attempt",
            "related_operation_id",
        ];
        if let Some(fields) = fields.as_object() {
            for (key, value) in fields {
                if FIELDS.contains(&key.as_str()) {
                    event[key] = value.clone();
                }
            }
        }
        if let Some(dir) = directory()
            && let Ok(mut line) = serde_json::to_vec(&event)
        {
            line.push(b'\n');
            // A filesystem error must not break the operation being diagnosed.
            let _ = append(&dir, &line, FILE_LIMIT);
        }
    }
}

/// Default per-user diagnostics directory, honoring the app data override.
pub fn directory() -> Option<PathBuf> {
    let root = std::env::var("TESHI_APP_DATA_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(|value| PathBuf::from(value.trim()))
        .or_else(|| dirs::data_dir().map(|base| base.join("teshi")))?;
    Some(root.join("diagnostics"))
}

fn log_path(dir: &Path, generation: usize) -> PathBuf {
    if generation == 0 {
        dir.join("operations.jsonl")
    } else {
        dir.join(format!("operations.{generation}.jsonl"))
    }
}

fn lock(dir: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("operations.lock"))?;
    file.lock()?;
    Ok(file)
}

fn append(dir: &Path, line: &[u8], limit: u64) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    let _lock = lock(dir)?;
    let current = log_path(dir, 0);
    if current
        .metadata()
        .is_ok_and(|meta| meta.len() + line.len() as u64 > limit)
    {
        let oldest = log_path(dir, GENERATIONS - 1);
        if oldest.exists() {
            fs::remove_file(oldest)?;
        }
        for index in (0..GENERATIONS - 1).rev() {
            let source = log_path(dir, index);
            if source.exists() {
                fs::rename(source, log_path(dir, index + 1))?;
            }
        }
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(current)?.write_all(line)
}

/// Read a timeline by operation, turn or attachment ID across retained generations.
///
/// # Errors
/// Returns an I/O error if the available log files cannot be read.
pub fn show(id: Id) -> io::Result<Vec<Value>> {
    let Some(dir) = directory().filter(|dir| dir.is_dir()) else {
        return Ok(Vec::new());
    };
    let _lock = lock(&dir)?;
    let mut events = Vec::new();
    for generation in (0..GENERATIONS).rev() {
        let file = match File::open(log_path(&dir, generation)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for line in BufReader::new(file).lines() {
            if let Ok(event) = serde_json::from_str::<Value>(&line?) {
                events.push(event);
            }
        }
    }
    Ok(timeline(&events, id))
}

fn attachment_references(event: &Value) -> impl Iterator<Item = &Value> {
    event["attachment_ids"].as_array().into_iter().flatten()
}

fn timeline(events: &[Value], id: Id) -> Vec<Value> {
    let id = id.to_string();

    let mut operations = HashSet::new();
    let mut attachments = HashSet::new();
    attachments.insert(id.as_str());
    for event in events {
        if ["operation_id", "turn_id", "attachment_id"]
            .iter()
            .any(|key| event[key].as_str() == Some(&id))
        {
            operations.extend(event["operation_id"].as_str());
            attachments.extend(event["attachment_id"].as_str());
        }
    }
    // Join captures, sends and previews through the attachment IDs. Limit
    // operation links to ancestors so querying an old turn doesn't pull in
    // every later operation that reused its ACP connection.
    for event in events {
        if attachment_references(event)
            .any(|field| field.as_str().is_some_and(|id| attachments.contains(id)))
        {
            operations.extend(event["operation_id"].as_str());
        }
    }
    loop {
        let mut related = HashSet::new();
        for event in events {
            if event["operation_id"]
                .as_str()
                .is_some_and(|id| operations.contains(id))
            {
                related.extend(event["related_operation_id"].as_str());
                attachments.extend(attachment_references(event).filter_map(Value::as_str));
            }
            if event["attachment_id"]
                .as_str()
                .is_some_and(|id| attachments.contains(id))
            {
                related.extend(event["operation_id"].as_str());
            }
        }
        let previous = operations.len();
        operations.extend(related);
        if operations.len() == previous {
            break;
        }
    }
    events
        .iter()
        .filter(|event| {
            event["operation_id"]
                .as_str()
                .is_some_and(|id| operations.contains(id))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_during_writes_and_retains_the_latest_generations() {
        let dir = tempfile::tempdir().unwrap();
        for value in 0..6 {
            append(dir.path(), format!("{value}\n").as_bytes(), 2).unwrap();
        }
        for index in 0..GENERATIONS {
            assert_eq!(
                fs::read_to_string(log_path(dir.path(), index)).unwrap(),
                format!("{}\n", 5 - index)
            );
        }
    }

    #[test]
    fn correlation_ids_have_a_fixed_wire_format() {
        let id = Id::generate();
        assert_eq!(id.to_string().len(), 16);
        assert_eq!(serde_json::from_value::<Id>(json!(id)).unwrap(), id);
        assert!(serde_json::from_value::<Id>(json!("../operations.jsonl")).is_err());
    }
}
