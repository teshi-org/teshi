//! External IM adapters receive one JSON value over stdin. Their argv is constant.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

const MAX_BYTES: u64 = 1_048_576;

#[derive(Deserialize)]
pub(super) struct Batch {
    pub(super) cursor: String,
    pub(super) messages: Vec<Message>,
}

#[derive(Deserialize)]
pub(super) struct Message {
    pub(super) message_id: String,
    pub(super) sender: String,
    pub(super) thread: String,
    pub(super) direction: String,
    pub(super) text: String,
}

/// Only trusted local executables may participate. Windows batch scripts
/// implicitly invoke a shell even when passed to Command::new.
pub(super) fn validate(argv: &[String]) -> Result<()> {
    let program = Path::new(argv.first().context("missing adapter executable")?);
    ensure!(
        program.is_absolute() && program.is_file(),
        "adapter must be an absolute executable path"
    );
    ensure!(
        !program
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "bat" | "cmd")),
        "batch adapters are unsupported"
    );
    Ok(())
}

pub(super) async fn invoke(argv: &[String], payload: &Value) -> Result<Vec<u8>> {
    let mut input = serde_json::to_vec(payload)?;
    input.push(b'\n');
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("start IM adapter")?;
    let mut stdin = child.stdin.take().context("missing adapter stdin")?;
    let mut stdout = child
        .stdout
        .take()
        .context("missing adapter stdout")?
        .take(MAX_BYTES + 1);
    let mut bytes = Vec::new();
    // Bound both streams and wall time, including adapters which never read stdin.
    let status = tokio::time::timeout(Duration::from_secs(20), async {
        let send = async move {
            stdin.write_all(&input).await?;
            stdin.shutdown().await
        };
        let receive = async {
            stdout.read_to_end(&mut bytes).await?;
            ensure!(
                bytes.len() as u64 <= MAX_BYTES,
                "adapter output exceeds 1 MiB"
            );
            Ok::<_, anyhow::Error>(())
        };
        let (_, _, status) = tokio::try_join!(
            async { Ok::<_, anyhow::Error>(send.await?) },
            receive,
            async { Ok::<_, anyhow::Error>(child.wait().await?) }
        )?;
        Ok::<_, anyhow::Error>(status)
    })
    .await
    .context("IM adapter timeout")??;
    ensure!(status.success(), "IM adapter exited with {status}");
    Ok(bytes)
}
