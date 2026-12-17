//! WebSocket framing shared by the daemon and its reconnecting client.

use anyhow::{Context, Result, bail};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Response;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::protocol::ServerMessage;

// Older v1 clients omit the header and continue to receive JSON text messages.
pub(crate) const CHUNK_HEADER: &str = "x-teshi-chunked-messages";
pub(crate) const CHUNK_PAYLOAD_BYTES: usize = 1024 * 1024;
pub(crate) const LEGACY_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const CLIENT_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const MORE: u8 = 0;
const FINAL: u8 = 1;

#[allow(
    clippy::disallowed_methods,
    reason = "The transport owns the socket limits."
)]
pub(crate) async fn connect(
    request: impl IntoClientRequest + Unpin,
) -> tokio_tungstenite::tungstenite::Result<(WebSocketStream<MaybeTlsStream<TcpStream>>, Response)>
{
    let config = WebSocketConfig {
        max_message_size: Some(LEGACY_MESSAGE_BYTES),
        max_frame_size: Some(LEGACY_MESSAGE_BYTES),
        ..WebSocketConfig::default()
    };
    tokio_tungstenite::connect_async_with_config(request, Some(config), false).await
}

pub(crate) fn chunk(payload: &[u8], is_final: bool) -> Vec<u8> {
    let mut frame = Vec::with_capacity(1 + payload.len());
    frame.push(if is_final { FINAL } else { MORE });
    frame.extend_from_slice(payload);
    frame
}

/// Reassemble one daemon message at a time. The connection must be reset on a framing error.
#[derive(Default)]
pub(crate) struct ServerMessageDecoder {
    partial: Vec<u8>,
}

impl ServerMessageDecoder {
    pub(crate) fn text(&self, text: &str) -> Result<ServerMessage> {
        if !self.partial.is_empty() {
            bail!("daemon interrupted a chunked message");
        }
        serde_json::from_str(text).context("decode daemon message")
    }

    pub(crate) fn binary(&mut self, frame: &[u8]) -> Result<Option<ServerMessage>> {
        let Some((&flag, payload)) = frame.split_first() else {
            bail!("empty daemon message frame");
        };
        if payload.is_empty()
            || payload.len() > CHUNK_PAYLOAD_BYTES
            || !matches!(flag, MORE | FINAL)
        {
            bail!("invalid daemon message frame");
        }
        self.partial
            .try_reserve(payload.len())
            .context("allocate daemon message")?;
        self.partial.extend_from_slice(payload);
        if flag == MORE {
            return Ok(None);
        }
        let message =
            serde_json::from_slice(&self.partial).context("decode chunked daemon message");
        self.partial = Vec::new();
        message.map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_payload_limit_and_split_utf8_are_checked() {
        let mut decoder = ServerMessageDecoder::default();
        let mut oversized = vec![b'x'; CHUNK_PAYLOAD_BYTES + 2];
        oversized[0] = MORE;
        assert!(decoder.binary(&oversized).is_err());

        let prefix = r#"{"type":"error","req_id":null,"code":"test","message":""#;
        let message = format!(
            "{prefix}{}历\"}}",
            "x".repeat(CHUNK_PAYLOAD_BYTES - prefix.len() - 1)
        );
        let (first, rest) = message.as_bytes().split_at(CHUNK_PAYLOAD_BYTES);
        assert!(decoder.binary(&chunk(first, false)).unwrap().is_none());
        assert!(decoder.text(r#"{"type":"shutting_down"}"#).is_err());
        assert!(matches!(
            decoder.binary(&chunk(rest, true)).unwrap(),
            Some(ServerMessage::Error { message, .. }) if message.ends_with('历')
        ));
        assert!(matches!(
            decoder.text(r#"{"type":"shutting_down"}"#).unwrap(),
            ServerMessage::ShuttingDown
        ));
    }
}
