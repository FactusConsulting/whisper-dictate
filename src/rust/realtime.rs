//! OpenAI-only WebSocket transport. Never forward a key to a redirect or a configured STT host.
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error, Message, WebSocket};

pub(crate) enum Intent {
    Transcription,
    #[cfg(all(
        feature = "audio-capture",
        feature = "rust-hotkeys",
        any(windows, target_os = "linux")
    ))]
    Speech,
}

impl Intent {
    fn endpoint(self) -> &'static str {
        match self {
            Self::Transcription => "wss://api.openai.com/v1/realtime?intent=transcription",
            #[cfg(all(
                feature = "audio-capture",
                feature = "rust-hotkeys",
                any(windows, target_os = "linux")
            ))]
            Self::Speech => "wss://api.openai.com/v1/realtime?model=gpt-realtime-2.1-mini",
        }
    }
}

pub(crate) struct Socket(WebSocket<MaybeTlsStream<TcpStream>>);

pub(crate) fn connect(api_key: &str, intent: Intent, timeout: Duration) -> Result<Socket> {
    let mut request = intent.endpoint().into_client_request()?;
    if api_key.trim().is_empty() {
        bail!("Set an OpenAI API key before starting Realtime.");
    }
    let mut bearer = http::HeaderValue::from_str(&format!("Bearer {}", api_key.trim()))
        .context("Invalid OpenAI API key")?;
    bearer.set_sensitive(true);
    request
        .headers_mut()
        .insert(http::header::AUTHORIZATION, bearer);
    let deadline = Instant::now() + timeout;
    let stream = ("api.openai.com", 443)
        .to_socket_addrs()?
        .find_map(|address| {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            TcpStream::connect_timeout(&address, remaining.min(Duration::from_secs(5))).ok()
        })
        .context("Could not connect to OpenAI Realtime")?;
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .context("Realtime connection timed out")?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(remaining))?;
    stream.set_write_timeout(Some(remaining.min(Duration::from_secs(5))))?;
    let config = WebSocketConfig::default().max_message_size(Some(4 * 1024 * 1024));
    // client_tls_with_config performs a single upgrade, unlike connect(), which follows redirects.
    let (socket, _) = tungstenite::client_tls_with_config(request, stream, Some(config), None)
        .map_err(|error| match error {
            tungstenite::HandshakeError::Failure(Error::Http(response)) => anyhow!(
                "OpenAI Realtime refused the connection ({})",
                response.status()
            ),
            _ => anyhow!("OpenAI Realtime TLS or WebSocket handshake failed"),
        })?;
    let MaybeTlsStream::Rustls(tls) = socket.get_ref() else {
        bail!("OpenAI Realtime requires TLS");
    };
    tls.sock.set_read_timeout(Some(Duration::from_millis(50)))?;
    Ok(Socket(socket))
}

impl Socket {
    pub(crate) fn send(&mut self, value: Value) -> Result<()> {
        self.0
            .send(Message::Text(value.to_string().into()))
            .map_err(|_| anyhow!("OpenAI Realtime write failed"))
    }

    pub(crate) fn receive(&mut self) -> Result<Option<Value>> {
        match self.0.read() {
            Ok(Message::Text(text)) => parse_event(&text).map(Some),
            Ok(Message::Ping(_)) => {
                self.0.flush().context("Realtime keepalive failed")?;
                Ok(None)
            }
            Ok(Message::Pong(_)) => Ok(None),
            Err(Error::Io(error))
                if matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
            {
                Ok(None)
            }
            Ok(Message::Close(_)) | Err(_) => {
                bail!("OpenAI Realtime connection closed before completion")
            }
            _ => bail!("Unexpected non-text OpenAI Realtime message"),
        }
    }
}

fn parse_event(text: &str) -> Result<Value> {
    let event: Value = serde_json::from_str(text).context("Invalid OpenAI Realtime event")?;
    match event["type"].as_str() {
        // Provider messages can quote the submitted text. Never copy them into runtime logs.
        Some("error") => {
            bail!("OpenAI Realtime rejected the request. Check model access, settings and quota.")
        }
        None => bail!("Missing OpenAI Realtime event type"),
        Some(_) => Ok(event),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejection_does_not_echo_private_input() {
        let error =
            parse_event(r#"{"type":"error","error":{"message":"invalid secret selection"}}"#)
                .unwrap_err();
        assert!(!format!("{error:#}").contains("secret selection"));
        assert!(parse_event(r#"{"text":"not an event"}"#).is_err());
    }
}
