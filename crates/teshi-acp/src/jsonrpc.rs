use std::{collections::HashMap, sync::Arc};
use teshi_core::diagnostics::{Id, Operation};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{Mutex, mpsc, oneshot},
};

use crate::error::{AcpError, AcpResult};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JsonRpcId {
    Number(u64),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JsonRpcMessage {
    Request {
        id: JsonRpcId,
        method: String,
        params: Value,
    },
    Response {
        id: JsonRpcId,
        result: Value,
    },
    Error {
        id: Option<JsonRpcId>,
        error: JsonRpcError,
    },
    Notification {
        method: String,
        params: Value,
    },
}

pub fn parse_line(line: &str) -> AcpResult<Option<JsonRpcMessage>> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.trim().is_empty() {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_str(line).map_err(|e| AcpError::ProtocolDecode(e.to_string()))?;
    parse_value(value).map(Some)
}

pub fn parse_value(value: Value) -> AcpResult<JsonRpcMessage> {
    let obj = value
        .as_object()
        .ok_or_else(|| AcpError::ProtocolDecode("JSON-RPC message must be an object".into()))?;
    if obj.get("jsonrpc") != Some(&Value::String("2.0".into())) {
        return Err(AcpError::ProtocolViolation("jsonrpc must equal 2.0".into()));
    }
    if let Some(method) = obj.get("method").and_then(Value::as_str) {
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        if let Some(id) = obj.get("id") {
            Ok(JsonRpcMessage::Request {
                id: parse_id(id)?,
                method: method.to_string(),
                params,
            })
        } else {
            Ok(JsonRpcMessage::Notification {
                method: method.to_string(),
                params,
            })
        }
    } else if let Some(error) = obj.get("error") {
        let id = obj
            .get("id")
            .filter(|v| !v.is_null())
            .map(parse_id)
            .transpose()?;
        let error: JsonRpcError = serde_json::from_value(error.clone())
            .map_err(|e| AcpError::ProtocolDecode(e.to_string()))?;
        Ok(JsonRpcMessage::Error { id, error })
    } else if obj.contains_key("result") {
        let id = obj
            .get("id")
            .ok_or_else(|| AcpError::ProtocolViolation("response missing id".into()))
            .and_then(parse_id)?;
        Ok(JsonRpcMessage::Response {
            id,
            result: obj.get("result").cloned().unwrap_or(Value::Null),
        })
    } else {
        Err(AcpError::ProtocolViolation(
            "message is neither request, response, nor notification".into(),
        ))
    }
}

fn parse_id(value: &Value) -> AcpResult<JsonRpcId> {
    if let Some(n) = value.as_u64() {
        return Ok(JsonRpcId::Number(n));
    }
    if let Some(s) = value.as_str() {
        return Ok(JsonRpcId::String(s.to_string()));
    }
    Err(AcpError::ProtocolViolation("invalid JSON-RPC id".into()))
}

pub fn request(id: JsonRpcId, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

pub fn response(id: JsonRpcId, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn error_response(id: Option<JsonRpcId>, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

pub async fn write_message<W: AsyncWrite + Unpin>(writer: &mut W, value: &Value) -> AcpResult<()> {
    let mut bytes =
        serde_json::to_vec(value).map_err(|e| AcpError::ProtocolDecode(e.to_string()))?;
    bytes.push(b'\n');
    writer
        .write_all(&bytes)
        .await
        .map_err(|_| AcpError::ProcessExited)?;
    writer.flush().await.map_err(|_| AcpError::ProcessExited)
}

pub async fn read_next<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> AcpResult<Option<JsonRpcMessage>> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| AcpError::ProtocolDecode(e.to_string()))?;
        if n == 0 {
            return Ok(None);
        }
        if let Some(msg) = parse_line(&line)? {
            return Ok(Some(msg));
        }
    }
}

struct PendingRequest {
    tx: oneshot::Sender<AcpResult<Value>>,
    method: String,
    operation: Option<Operation>,
    started: std::time::Instant,
}

pub struct JsonRpcPeer<W> {
    pub(crate) conn_id: Id,
    closed: Arc<std::sync::atomic::AtomicBool>,
    writer: Arc<Mutex<Option<W>>>,
    pending: Arc<Mutex<HashMap<JsonRpcId, PendingRequest>>>,
    next_id: Arc<std::sync::atomic::AtomicU64>,
}

impl<W> Clone for JsonRpcPeer<W> {
    fn clone(&self) -> Self {
        Self {
            conn_id: self.conn_id,
            closed: Arc::clone(&self.closed),
            writer: Arc::clone(&self.writer),
            pending: Arc::clone(&self.pending),
            next_id: Arc::clone(&self.next_id),
        }
    }
}

impl<W: AsyncWrite + Unpin + Send + 'static> JsonRpcPeer<W> {
    pub fn new(writer: W) -> Self {
        Self {
            conn_id: Id::generate(),
            closed: Default::default(),
            writer: Arc::new(Mutex::new(Some(writer))),
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: Arc::new(std::sync::atomic::AtomicU64::new(1)),
        }
    }

    pub async fn request(&self, method: &str, params: Value) -> AcpResult<Value> {
        let (_id, rx) = self.send_request(method, params).await?;
        rx.await.unwrap_or(Err(AcpError::ProcessExited))
    }

    pub async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: std::time::Duration,
    ) -> AcpResult<Value> {
        let (id, rx) = self.send_request(method, params).await?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(result) => result.unwrap_or(Err(AcpError::ProcessExited)),
            Err(_) => {
                let error = AcpError::Timeout(timeout);
                self.finish(&id, Err(error), None).await;
                Err(AcpError::Timeout(timeout))
            }
        }
    }

    pub(crate) async fn send_request(
        &self,
        method: &str,
        params: Value,
    ) -> AcpResult<(JsonRpcId, oneshot::Receiver<AcpResult<Value>>)> {
        let id = JsonRpcId::Number(
            self.next_id
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        );
        let (tx, rx) = oneshot::channel();
        let operation = Operation::current();
        let started = std::time::Instant::now();
        let request = PendingRequest {
            tx,
            method: method.to_owned(),
            operation,
            started,
        };
        if let Some(op) = operation {
            op.record(
                "acp",
                "rpc_request",
                "started",
                json!({
                    "conn_id": self.conn_id, "rpc_method": method, "rpc_id": id,
                }),
            );
        }
        {
            let mut pending = self.pending.lock().await;
            if self.closed.load(std::sync::atomic::Ordering::Acquire) {
                drop(pending);
                self.finish_pending(&id, request, Err(AcpError::ProcessExited), None);
                return Err(AcpError::ProcessExited);
            }
            pending.insert(id.clone(), request);
        }
        let msg = crate::jsonrpc::request(id.clone(), method, params);
        let write_result = {
            let mut writer = self.writer.lock().await;
            match writer.as_mut() {
                Some(writer) => write_message(writer, &msg).await,
                None => Err(AcpError::ProcessExited),
            }
        };
        if let Err(e) = write_result {
            self.finish(&id, Err(AcpError::ProcessExited), None).await;
            return Err(e);
        }
        if let Some(op) = operation
            && method == "session/prompt"
        {
            op.record(
                "acp",
                "dispatched_to_acp",
                "ok",
                json!({
                    "conn_id": self.conn_id, "rpc_method": method, "rpc_id": id,
                }),
            );
        }
        Ok((id, rx))
    }

    pub async fn notify(&self, method: &str, params: Value) -> AcpResult<()> {
        let msg = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        let mut writer = self.writer.lock().await;
        write_message(writer.as_mut().ok_or(AcpError::ProcessExited)?, &msg).await
    }

    /// Close and release the shared output handle, including for surviving clones.
    /// Repeated closes succeed; subsequent writes fail with `ProcessExited`.
    ///
    /// # Errors
    /// Returns `ProcessExited` if the writer cannot shut down. Its handle is
    /// released even on that error path.
    pub async fn close(&self) -> AcpResult<()> {
        // AsyncWrite::shutdown does not necessarily close a Windows child
        // pipe. Drop the owned handle even while reader/dispatcher clones live,
        // so a cooperative agent observes EOF before the shutdown deadline.
        let writer = self.writer.lock().await.take();
        if let Some(mut writer) = writer {
            writer
                .shutdown()
                .await
                .map_err(|_| AcpError::ProcessExited)?;
        }
        Ok(())
    }

    pub async fn respond(&self, id: JsonRpcId, result: Value) -> AcpResult<()> {
        let mut writer = self.writer.lock().await;
        write_message(
            writer.as_mut().ok_or(AcpError::ProcessExited)?,
            &response(id, result),
        )
        .await
    }

    pub async fn respond_error(
        &self,
        id: Option<JsonRpcId>,
        code: i64,
        message: impl Into<String>,
    ) -> AcpResult<()> {
        let mut writer = self.writer.lock().await;
        write_message(
            writer.as_mut().ok_or(AcpError::ProcessExited)?,
            &error_response(id, code, message),
        )
        .await
    }

    pub async fn complete_response(&self, id: &JsonRpcId, value: AcpResult<Value>) -> bool {
        self.finish(id, value, None).await
    }

    async fn finish(
        &self,
        id: &JsonRpcId,
        value: AcpResult<Value>,
        remote_code: Option<i64>,
    ) -> bool {
        let pending = self.pending.lock().await.remove(id);
        if let Some(pending) = pending {
            self.finish_pending(id, pending, value, remote_code);
            true
        } else {
            false
        }
    }

    fn finish_pending(
        &self,
        id: &JsonRpcId,
        pending: PendingRequest,
        value: AcpResult<Value>,
        remote_code: Option<i64>,
    ) {
        if let Some(op) = pending.operation {
            let code = value.as_ref().err().map(AcpError::diagnostic_code);
            op.record(
                "acp",
                "rpc_response",
                if value.is_ok() { "ok" } else { "failed" },
                json!({
                    "conn_id": self.conn_id, "rpc_method": pending.method, "rpc_id": id,
                    "duration_ms": pending.started.elapsed().as_millis(),
                    "error_code": code, "jsonrpc_error_code": remote_code,
                    "timeout_stage": (code == Some("timeout")).then_some(&pending.method),
                }),
            );
        }
        let _ = pending.tx.send(value);
    }

    pub async fn fail_all(&self, err: AcpError) {
        self.closed
            .store(true, std::sync::atomic::Ordering::Release);
        let pending = std::mem::take(&mut *self.pending.lock().await);
        for (id, request) in pending {
            self.finish_pending(
                &id,
                request,
                Err(match &err {
                    AcpError::ProcessExited => AcpError::ProcessExited,
                    AcpError::Cancelled => AcpError::Cancelled,
                    AcpError::ProtocolDecode(message) => AcpError::ProtocolDecode(message.clone()),
                    _ => AcpError::ProtocolViolation(err.to_string()),
                }),
                None,
            );
        }
    }
}

pub(crate) enum InboundMessage {
    JsonRpc(JsonRpcMessage),
    Fence(oneshot::Sender<()>),
    Closed,
}

enum InboundSender {
    Raw(mpsc::Sender<JsonRpcMessage>),
    Internal(mpsc::Sender<InboundMessage>),
}

impl InboundSender {
    async fn send(&self, msg: JsonRpcMessage) -> bool {
        match self {
            Self::Raw(tx) => tx.send(msg).await.is_ok(),
            Self::Internal(tx) => tx.send(InboundMessage::JsonRpc(msg)).await.is_ok(),
        }
    }

    async fn close(&self) {
        if let Self::Internal(tx) = self {
            let _ = tx.send(InboundMessage::Closed).await;
        }
    }
}

pub async fn reader_loop<R, W>(
    reader: R,
    peer: JsonRpcPeer<W>,
    inbound: mpsc::Sender<JsonRpcMessage>,
) where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    reader_loop_inner(reader, peer, InboundSender::Raw(inbound), None).await;
}

pub(crate) async fn reader_loop_with_liveness<R, W>(
    reader: R,
    peer: JsonRpcPeer<W>,
    inbound: mpsc::Sender<InboundMessage>,
    liveness: Option<(
        Arc<std::sync::atomic::AtomicBool>,
        tokio::sync::watch::Sender<bool>,
    )>,
) where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    reader_loop_inner(reader, peer, InboundSender::Internal(inbound), liveness).await;
}

/// Maximum characters kept from an agent-supplied JSON-RPC error detail.
const ERROR_DETAIL_MAX_CHARS: usize = 400;

/// User-facing text for a JSON-RPC error response.
///
/// Agents such as codex-acp report quota and other failures as a generic
/// `Internal error` envelope with the actionable explanation in
/// `data.message`, so keep that detail instead of surfacing only the envelope.
fn error_response_message(error: &JsonRpcError) -> String {
    let detail = error
        .data
        .as_ref()
        .and_then(|data| {
            data.get("message")
                .and_then(Value::as_str)
                .or_else(|| data.pointer("/error/message").and_then(Value::as_str))
        })
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let Some(detail) = detail else {
        return error.message.clone();
    };
    let envelope = error.message.trim();
    let combined = if envelope.is_empty() || envelope == detail {
        detail.to_string()
    } else {
        format!("{envelope}: {detail}")
    };
    let mut end = combined.len();
    for (count, (index, _)) in combined.char_indices().enumerate() {
        if count == ERROR_DETAIL_MAX_CHARS {
            end = index;
            break;
        }
    }
    let mut bounded = combined[..end].trim_end().to_string();
    if end < combined.len() {
        bounded.push('…');
    }
    bounded
}

fn error_response_to_acp_error(error: &JsonRpcError) -> AcpError {
    let message = error.message.to_ascii_lowercase();
    // ACP agents also use -32000 for ordinary server failures (session not
    // found/closed, list unavailable); only an auth wording means login is needed.
    if error.code == -32000 && (message.contains("auth") || message.contains("login")) {
        AcpError::AuthenticationRequired
    } else {
        AcpError::ProtocolViolation(error_response_message(error))
    }
}

async fn reader_loop_inner<R, W>(
    reader: R,
    peer: JsonRpcPeer<W>,
    inbound: InboundSender,
    liveness: Option<(
        Arc<std::sync::atomic::AtomicBool>,
        tokio::sync::watch::Sender<bool>,
    )>,
) where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let mut reader = BufReader::new(reader);
    loop {
        match read_next(&mut reader).await {
            Ok(Some(JsonRpcMessage::Response { id, result })) => {
                let _ = peer.complete_response(&id, Ok(result)).await;
            }
            Ok(Some(JsonRpcMessage::Error {
                id: Some(id),
                error,
            })) => {
                let _ = peer
                    .finish(
                        &id,
                        Err(error_response_to_acp_error(&error)),
                        Some(error.code),
                    )
                    .await;
            }
            Ok(Some(msg)) => {
                if !inbound.send(msg).await {
                    break;
                }
            }
            Ok(None) => {
                peer.fail_all(AcpError::ProcessExited).await;
                break;
            }
            Err(e) => {
                peer.fail_all(e).await;
                break;
            }
        }
    }
    if let Some((alive, exit_tx)) = liveness {
        alive.store(false, std::sync::atomic::Ordering::SeqCst);
        let _ = exit_tx.send(true);
    }
    inbound.close().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[test]
    fn error_response_message_keeps_agent_detail() {
        let quota = JsonRpcError {
            code: -32603,
            message: "Internal error".into(),
            data: Some(json!({
                "message": "You've hit your usage limit. Upgrade to Pro.",
                "codexErrorInfo": "usageLimitExceeded"
            })),
        };
        assert_eq!(
            error_response_message(&quota),
            "Internal error: You've hit your usage limit. Upgrade to Pro."
        );
        let plain = JsonRpcError {
            code: -32603,
            message: "boom".into(),
            data: None,
        };
        assert_eq!(error_response_message(&plain), "boom");
        let same = JsonRpcError {
            code: -32000,
            message: "   ".into(),
            data: Some(json!({ "error": { "message": "session closed" } })),
        };
        assert_eq!(error_response_message(&same), "session closed");
        let auth = JsonRpcError {
            code: -32000,
            message: "Authentication required".into(),
            data: None,
        };
        assert!(matches!(
            error_response_to_acp_error(&auth),
            AcpError::AuthenticationRequired
        ));
        let server_error = JsonRpcError {
            code: -32000,
            message: "session not found".into(),
            data: None,
        };
        assert!(matches!(
            error_response_to_acp_error(&server_error),
            AcpError::ProtocolViolation(ref text) if text == "session not found"
        ));
        assert!(matches!(
            error_response_to_acp_error(&quota),
            AcpError::ProtocolViolation(ref text)
                if text == "Internal error: You've hit your usage limit. Upgrade to Pro."
        ));
    }

    #[test]
    fn parses_complete_and_empty_and_malformed() {
        assert!(parse_line("\n").unwrap().is_none());
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","method":"x"}"#).unwrap(),
            Some(JsonRpcMessage::Notification { .. })
        ));
        assert!(parse_line("not-json").is_err());
        assert!(parse_line("[]").is_err());
    }

    #[tokio::test]
    async fn reads_split_and_multiple_lines() {
        let (mut w, r) = tokio::io::duplex(1024);
        let task = tokio::spawn(async move {
            w.write_all(br#"{"jsonrpc":"2.0","method":"a"}"#)
                .await
                .unwrap();
            w.write_all(b"\n").await.unwrap();
            w.write_all(
                br#"{"jsonrpc":"2.0","method":"b"}
"#,
            )
            .await
            .unwrap();
        });
        let mut reader = BufReader::new(r);
        let a = read_next(&mut reader).await.unwrap().unwrap();
        let b = read_next(&mut reader).await.unwrap().unwrap();
        task.await.unwrap();
        assert!(matches!(a, JsonRpcMessage::Notification { method, .. } if method == "a"));
        assert!(matches!(b, JsonRpcMessage::Notification { method, .. } if method == "b"));
    }

    #[tokio::test]
    async fn timed_out_request_is_removed_from_pending() {
        let (client_io, _server_io) = tokio::io::duplex(4096);
        let (_r, w) = tokio::io::split(client_io);
        let peer = JsonRpcPeer::new(w);

        assert!(matches!(
            peer.request_with_timeout("slow", Value::Null, std::time::Duration::from_millis(1))
                .await,
            Err(AcpError::Timeout(_))
        ));
        assert!(peer.pending.lock().await.is_empty());
    }

    #[tokio::test]
    async fn close_releases_child_stdin_while_peer_clones_survive() {
        let mut command = if cfg!(windows) {
            let mut command = tokio::process::Command::new("cmd.exe");
            command.args(["/d", "/c", "more >nul"]);
            command
        } else {
            let mut command = tokio::process::Command::new("sh");
            command.args(["-c", "cat >/dev/null"]);
            command
        };
        let mut child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let peer = JsonRpcPeer::new(child.stdin.take().unwrap());
        let other = peer.clone();
        peer.close().await.unwrap();
        let status = tokio::time::timeout(std::time::Duration::from_secs(2), child.wait())
            .await
            .expect("cooperative child must observe EOF before all peers are dropped")
            .unwrap();
        assert!(status.success());
        assert!(matches!(
            other.request("closed", Value::Null).await,
            Err(AcpError::ProcessExited)
        ));
        assert!(peer.pending.lock().await.is_empty());
        other.close().await.unwrap();
    }

    #[tokio::test]
    async fn correlates_out_of_order_and_unknown() {
        let (client_io, mut server_io) = tokio::io::duplex(4096);
        let (r, w) = tokio::io::split(client_io);
        let peer = JsonRpcPeer::new(w);
        let (tx, _rx) = mpsc::channel(4);
        tokio::spawn(reader_loop(r, peer.clone(), tx));
        let a = tokio::spawn({
            let peer = peer.clone();
            async move { peer.request("a", Value::Null).await.unwrap() }
        });
        let b = tokio::spawn({
            let peer = peer.clone();
            async move { peer.request("b", Value::Null).await.unwrap() }
        });
        let mut lines = BufReader::new(&mut server_io);
        let mut l1 = String::new();
        let mut l2 = String::new();
        lines.read_line(&mut l1).await.unwrap();
        lines.read_line(&mut l2).await.unwrap();
        let v1: Value = serde_json::from_str(&l1).unwrap();
        let v2: Value = serde_json::from_str(&l2).unwrap();
        let id1 = v1["id"].clone();
        let id2 = v2["id"].clone();
        drop(lines);
        server_io
            .write_all(format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":2}}\n", id2).as_bytes())
            .await
            .unwrap();
        server_io
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":999,\"result\":0}\n")
            .await
            .unwrap();
        server_io
            .write_all(format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":1}}\n", id1).as_bytes())
            .await
            .unwrap();
        assert_eq!(a.await.unwrap(), json!(1));
        assert_eq!(b.await.unwrap(), json!(2));
    }
}
