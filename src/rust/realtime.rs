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

pub(crate) struct Endpoint {
    url: &'static str,
    #[cfg(test)]
    port: Option<u16>,
}

impl Intent {
    pub(crate) fn endpoint(self) -> Endpoint {
        let url = match self {
            Self::Transcription => "wss://api.openai.com/v1/realtime?intent=transcription",
            #[cfg(all(
                feature = "audio-capture",
                feature = "rust-hotkeys",
                any(windows, target_os = "linux")
            ))]
            Self::Speech => "wss://api.openai.com/v1/realtime?model=gpt-realtime-2.1-mini",
        };
        Endpoint {
            url,
            #[cfg(test)]
            port: loopback::PORT.get(),
        }
    }
}

pub(crate) struct Socket(WebSocket<MaybeTlsStream<TcpStream>>);

pub(crate) fn connect(api_key: &str, endpoint: Endpoint, timeout: Duration) -> Result<Socket> {
    let mut request = endpoint.url.into_client_request()?;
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
    let address = ("api.openai.com", 443);
    #[cfg(test)]
    let address = if let Some(port) = endpoint.port {
        *request.uri_mut() = endpoint.url.replacen("wss:", "ws:", 1).parse()?;
        ("127.0.0.1", port)
    } else {
        address
    };
    let stream = address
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
    let tcp = match socket.get_ref() {
        MaybeTlsStream::Rustls(tls) => &tls.sock,
        #[cfg(test)]
        MaybeTlsStream::Plain(tcp) if endpoint.port.is_some() => tcp,
        _ => bail!("OpenAI Realtime requires TLS"),
    };
    tcp.set_read_timeout(Some(Duration::from_millis(50)))?;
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
pub(crate) mod loopback {
    use std::cell::Cell;
    use std::net::TcpListener;

    use super::*;

    // Capture on the initiating thread before the live worker takes over.
    thread_local! {
        pub(super) static PORT: Cell<Option<u16>> = const { Cell::new(None) };
    }

    pub(crate) fn with_peer<T>(run: impl FnOnce(&mut Peer) -> T) -> T {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                PORT.set(None);
            }
        }

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        assert!(PORT.get().is_none());
        let _reset = Reset;
        PORT.set(Some(listener.local_addr().unwrap().port()));
        run(&mut Peer {
            listener,
            socket: None,
        })
    }

    pub(crate) fn exchange<T>(serve: impl FnOnce(&mut Peer) + Send, run: impl FnOnce() -> T) -> T {
        with_peer(|peer| {
            std::thread::scope(|scope| {
                scope.spawn(move || serve(peer));
                run()
            })
        })
    }

    pub(crate) fn with_socket(run: impl FnOnce(Socket, &mut Peer)) {
        with_peer(|peer| {
            let endpoint = Intent::Transcription.endpoint();
            let client = std::thread::spawn(move || {
                connect("local-test", endpoint, Duration::from_secs(5)).unwrap()
            });
            peer.socket();
            run(client.join().unwrap(), peer);
        });
    }

    pub(crate) struct Peer {
        listener: TcpListener,
        socket: Option<WebSocket<TcpStream>>,
    }

    impl Peer {
        pub(super) fn accept(&self) -> TcpStream {
            let timeout = Duration::from_secs(5);
            let deadline = Instant::now() + timeout;
            loop {
                match self.listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream.set_read_timeout(Some(timeout)).unwrap();
                        stream.set_write_timeout(Some(timeout)).unwrap();
                        return stream;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(e) => panic!("Expected a Realtime connection: {e}"),
                }
            }
        }

        pub(crate) fn socket(&mut self) -> &mut WebSocket<TcpStream> {
            if self.socket.is_none() {
                self.socket = Some(tungstenite::accept(self.accept()).unwrap());
            }
            self.socket.as_mut().unwrap()
        }

        pub(crate) fn receive(&mut self) -> Value {
            let message = self.socket().read().unwrap();
            serde_json::from_str(message.to_text().unwrap()).unwrap()
        }

        pub(crate) fn send(&mut self, value: Value) {
            self.socket()
                .send(Message::text(value.to_string()))
                .unwrap();
        }

        pub(crate) fn expect_disconnect(&mut self) {
            match self.socket().read() {
                Ok(Message::Close(_)) | Err(Error::ConnectionClosed) => {}
                Err(Error::Protocol(
                    tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
                )) => {}
                Err(Error::Io(e))
                    if matches!(
                        e.kind(),
                        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                    ) => {}
                other => panic!("Expected disconnect without further messages: {other:?}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn dial(key: &str) -> Result<Socket> {
        connect(
            key,
            Intent::Transcription.endpoint(),
            Duration::from_secs(5),
        )
    }

    #[test]
    fn invalid_credentials_fail_before_an_upgrade() {
        loopback::with_peer(|_| {
            for key in ["  ", "private\nheader"] {
                let error = dial(key).err().unwrap();
                assert!(error.to_string().contains("API key"));
                assert!(!format!("{error:#}").contains("private"));
            }
        });
    }

    #[test]
    fn upgrade_never_follows_a_redirect_or_discloses_its_body() {
        use std::io::{BufRead, BufReader, Write};

        for (reply, reason) in [
            (
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: ws://127.0.0.1:1/\r\n\r\nprivate",
                "307",
            ),
            ("Not HTTP\r\n\r\nprivate", "handshake failed"),
        ] {
            let error = loopback::exchange(
                |peer| {
                    let mut stream = peer.accept();
                    let mut lines = BufReader::new(&stream).lines().map(|line| line.unwrap());
                    assert_eq!(
                        lines.next().unwrap(),
                        "GET /v1/realtime?intent=transcription HTTP/1.1"
                    );
                    assert!(lines
                        .take_while(|line| !line.is_empty())
                        .any(|line| line.eq_ignore_ascii_case("authorization: Bearer local-test")));
                    stream.write_all(reply.as_bytes()).unwrap();
                },
                || dial(" local-test "),
            )
            .err()
            .unwrap();
            assert!(error.to_string().contains(reason), "{error}");
            assert!(!format!("{error:#}").contains("private"));
        }
    }

    #[test]
    fn polling_and_keepalives_preserve_the_next_event_but_invalid_frames_fail() {
        loopback::with_socket(|mut socket, peer| {
            let server = peer.socket();
            assert_eq!(socket.receive().unwrap(), None);
            server.send(Message::Ping(vec![3, 5].into())).unwrap();
            assert_eq!(socket.receive().unwrap(), None);
            assert_eq!(server.read().unwrap(), Message::Pong(vec![3, 5].into()));
            server.send(Message::Pong(Default::default())).unwrap();
            assert_eq!(socket.receive().unwrap(), None);
            server
                .send(Message::text(r#"{"type":"session.created"}"#))
                .unwrap();
            assert_eq!(
                socket.receive().unwrap().unwrap()["type"],
                "session.created"
            );

            server.send(Message::Binary(vec![1].into())).unwrap();
            assert!(socket
                .receive()
                .unwrap_err()
                .to_string()
                .contains("non-text"));
            server.send(Message::text("{")).unwrap();
            assert!(socket
                .receive()
                .unwrap_err()
                .to_string()
                .contains("Invalid"));
            server.close(None).unwrap();
            assert!(socket.receive().unwrap_err().to_string().contains("closed"));
            assert!(socket
                .send(Value::Null)
                .unwrap_err()
                .to_string()
                .contains("write failed"));
        });
    }

    #[test]
    fn rejection_does_not_echo_private_input() {
        let error =
            parse_event(r#"{"type":"error","error":{"message":"invalid secret selection"}}"#)
                .unwrap_err();
        assert!(!format!("{error:#}").contains("secret selection"));
        assert!(parse_event(r#"{"text":"not an event"}"#).is_err());
    }

    /// rustls panics when it cannot pick one crypto provider from the crate
    /// features, so a dependency that adds a second one must fail here.
    #[test]
    fn tls_setup_selects_a_crypto_provider_without_panicking() {
        use std::io::{Read, Write};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        let server = std::thread::spawn(move || {
            let mut record_type = [0];
            peer.read_exact(&mut record_type).unwrap();
            let _ = peer.write_all(b"not a TLS server");
            record_type[0]
        });
        let request = "wss://localhost/".into_client_request().unwrap();

        assert!(tungstenite::client_tls_with_config(request, stream, None, None).is_err());
        assert_eq!(server.join().unwrap(), 0x16, "expected a TLS handshake");
    }
}
