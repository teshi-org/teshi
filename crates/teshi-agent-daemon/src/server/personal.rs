//! Browser sessions and channel credentials are scoped and expire independently of the manifest.
use super::*;
use crate::manager::assistant::{RemotePolicy, Request as AgentRequest};
use axum::extract::{DefaultBodyLimit, Path};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
struct Credentials {
    dist: Option<PathBuf>,
    ticket: Option<(String, Instant)>,
    sessions: HashMap<String, Instant>,
    channel: Option<(String, RemotePolicy)>,
}
pub(super) struct Access {
    port: u16,
    inner: AsyncMutex<Credentials>,
}
impl Access {
    pub(super) fn new(port: u16) -> Self {
        Self {
            port,
            inner: AsyncMutex::default(),
        }
    }
    fn local(&self, h: &HeaderMap) -> bool {
        let host = format!("127.0.0.1:{}", self.port);
        h.get(header::HOST).is_some_and(|v| v == &host)
            && h.get(header::ORIGIN)
                .is_none_or(|v| v == &format!("http://{host}"))
            && h.get("sec-fetch-site")
                .is_none_or(|v| v == "same-origin" || v == "none")
    }
    async fn browser(&self, h: &HeaderMap) -> bool {
        if !self.local(h) {
            return false;
        }
        let Some(value) = h
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
        else {
            return false;
        };
        self.inner
            .lock()
            .await
            .sessions
            .get(value)
            .is_some_and(|expires| *expires > Instant::now())
    }
}

pub(super) fn routes() -> Router<ServerState> {
    Router::new()
        .route(
            "/api/v1/agent",
            post(agent).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/v1/agent/login", post(login))
        .route("/api/v1/media/chat-images/{id}", get(media))
        .route("/assistant/", get(index))
        .route("/assistant/{*path}", get(asset))
}

fn error(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({"error":msg}))).into_response()
}
fn bearer(h: &HeaderMap, expected: &str) -> bool {
    h.get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|v| constant_time_eq(v.as_bytes(), expected.as_bytes()))
}
fn reply(body: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

async fn login(State(s): State<ServerState>, h: HeaderMap, Json(body): Json<Value>) -> Response {
    if !s.personal.local(&h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut auth = s.personal.inner.lock().await;
    let Some((ticket, expiry)) = auth.ticket.as_ref() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if *expiry <= Instant::now()
        || !body["ticket"]
            .as_str()
            .is_some_and(|v| constant_time_eq(ticket.as_bytes(), v.as_bytes()))
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    auth.ticket = None;
    let Ok(token) = generate_token() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    auth.sessions.retain(|_, until| *until > Instant::now());
    auth.sessions.insert(
        token.clone(),
        Instant::now() + Duration::from_secs(8 * 3600),
    );
    reply(json!({"token":token}))
}

async fn agent(
    State(s): State<ServerState>,
    h: HeaderMap,
    Json(req): Json<AgentRequest>,
) -> Response {
    let full = bearer(&h, &s.token);
    let policy = if full || s.personal.browser(&h).await {
        None
    } else {
        let auth = s.personal.inner.lock().await;
        let Some((_, policy)) = auth.channel.as_ref().filter(|(token, _)| bearer(&h, token)) else {
            return error(StatusCode::UNAUTHORIZED, "invalid credential");
        };
        if !matches!(
            req.op.as_str(),
            "status"
                | "events"
                | "send"
                | "send_queued_now"
                | "approve"
                | "stop"
                | "queue"
                | "pop_queue"
                | "clear_queue"
                | "history"
                | "set_settled"
                | "rename_session"
                | "close_session"
        ) || (!req.images.is_empty() && !policy.images)
            || (req.op == "history" && !policy.history)
            || (matches!(
                req.op.as_str(),
                "set_settled" | "rename_session" | "close_session"
            ) && !policy.session_manage)
            || (req.op == "approve"
                && req.option_id.is_none()
                && req.allow == Some(true)
                && !policy.files
                && !policy.commands)
        {
            return error(
                StatusCode::FORBIDDEN,
                "operation unavailable on this channel",
            );
        }
        Some(*policy)
    };
    if matches!(req.op.as_str(), "channel" | "web") {
        if !full {
            return error(StatusCode::FORBIDDEN, "local CLI required");
        }
        let Ok(token) = generate_token() else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let port = s.personal.port;
        let mut auth = s.personal.inner.lock().await;
        if req.op == "channel" {
            auth.channel = Some((
                token.clone(),
                RemotePolicy {
                    files: req.allow.unwrap_or(false),
                    commands: req.allow_commands,
                    summaries: req.include_summaries,
                    history: req.allow_history,
                    open_projects: req.allow_open_projects,
                    images: req.allow_images,
                    session_manage: req.allow_session_manage,
                },
            ));
            return reply(json!({"port":port,"token":token}));
        }
        let Some(dist) = req.dist.filter(|d| {
            d.is_absolute() && d.join("index.html").is_file() && d.join("assistant.js").is_file()
        }) else {
            return error(
                StatusCode::BAD_REQUEST,
                "missing assistant Web distribution; rebuild teshi-web",
            );
        };
        if auth.dist.as_ref() != Some(&dist) {
            auth.sessions.clear()
        }
        auth.dist = Some(dist);
        auth.ticket = Some((token.clone(), Instant::now() + Duration::from_secs(90)));
        return reply(json!({"url":format!("http://127.0.0.1:{port}/assistant/#ticket={token}")}));
    }
    use teshi_core::diagnostics::{Entry, Operation};
    if req.op == "image_read_failed" && policy.is_none() {
        let op = Operation::with_id(
            req.operation_id
                .unwrap_or_else(teshi_core::diagnostics::Id::generate),
            Entry::Web,
            false,
        );
        op.record("web", "capture", "failed", json!({
            "error_code":"browser_image_read_failed", "attachment_id":req.attachment_id, "source":req.source,
        }));
        return reply(json!({"operation_id":op.operation_id}));
    }
    let operation = matches!(req.op.as_str(), "send" | "send_queued_now").then(|| {
        let entry = if full || policy.is_some() {
            Entry::Cli
        } else {
            Entry::Web
        };
        Operation::with_id(
            req.operation_id
                .unwrap_or_else(teshi_core::diagnostics::Id::generate),
            entry,
            true,
        )
    });
    let mut manager = s.manager.lock().await;
    if let Some(op) = operation {
        let stage = if req.op == "send_queued_now" {
            "send_queued_now_received"
        } else if req.mode == "steer" {
            "steer_received"
        } else {
            "received"
        };
        op.record(
            "agent_daemon",
            stage,
            "ok",
            json!({
                "attachment_count": req.images.len(),
            }),
        );
        return match op.enter(|| manager.assistant_request(req, policy)) {
            Ok(mut result) => {
                result["operation_id"] = json!(op.operation_id);
                reply(result)
            }
            Err(e) => {
                op.record(
                    "agent_daemon",
                    "reject",
                    "failed",
                    json!({"error_code":"request_rejected"}),
                );
                let message = if policy.is_some() {
                    "request not permitted or target ambiguous; review local status".into()
                } else {
                    e.to_string()
                };
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error":message,"operation_id":op.operation_id})),
                )
                    .into_response()
            }
        };
    }
    match manager.assistant_request(req, policy) {
        Ok(v) => reply(v),
        Err(_) if policy.is_some() => error(
            StatusCode::BAD_REQUEST,
            "request not permitted or target ambiguous; review local status",
        ),
        Err(e) => error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

async fn media(State(s): State<ServerState>, h: HeaderMap, Path(id): Path<String>) -> Response {
    if !bearer(&h, &s.token) && !s.personal.browser(&h).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(attachment_id) = teshi_engine::chat_image_diagnostic_id(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let response = match (
        teshi_engine::chat_image_path(&id),
        teshi_engine::chat_image_mime(&id),
    ) {
        (Some(path), Some(mime)) => file(path, mime).await,
        _ => StatusCode::NOT_FOUND.into_response(),
    };
    teshi_core::diagnostics::Operation::new(teshi_core::diagnostics::Entry::Web, false).record(
        "agent_daemon",
        "preview_fetch",
        if response.status().is_success() {
            "ok"
        } else {
            "failed"
        },
        json!({"attachment_id":attachment_id}),
    );
    response
}

async fn file(path: PathBuf, mime: &'static str) -> Response {
    match tokio::fs::read(path).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "private, no-store"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::X_FRAME_OPTIONS, "DENY"),
                (header::REFERRER_POLICY, "no-referrer"),
                (
                    header::HeaderName::from_static("cross-origin-opener-policy"),
                    "same-origin",
                ),
                (
                    header::HeaderName::from_static("cross-origin-embedder-policy"),
                    "require-corp",
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn index(state: State<ServerState>, headers: HeaderMap) -> Response {
    asset(state, headers, Path("index.html".into())).await
}

async fn asset(State(s): State<ServerState>, h: HeaderMap, Path(path): Path<String>) -> Response {
    if !s.personal.local(&h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(root) = s.personal.inner.lock().await.dist.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match path.as_str() {
        "index.html" => "text/html; charset=utf-8",
        "main.js" | "assistant.js" | "pkg/teshi_web.js" => "text/javascript; charset=utf-8",
        "pkg/teshi_web_bg.wasm" => "application/wasm",
        "cjk.ttf" => {
            if !s.personal.browser(&h).await {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            let font = std::env::var_os("TESHI_CJK_FONT")
                .map(PathBuf::from)
                .into_iter()
                .chain([
                    PathBuf::from(r"C:\Windows\Fonts\msyh.ttc"),
                    PathBuf::from(r"C:\Windows\Fonts\simhei.ttf"),
                    PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
                ])
                .find(|p| p.is_file());
            if let Some(p) = font {
                return file(p, "font/ttf").await;
            }
            return StatusCode::NOT_FOUND.into_response();
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    file(root.join(path), mime).await
}
