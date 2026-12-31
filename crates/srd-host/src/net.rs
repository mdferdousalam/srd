//! The connection to `srd-server`.

use futures_util::{SinkExt, StreamExt};
use srd_proto::MAX_MESSAGE;
use srd_proto::identity::{Identity, SoftwareKey};
use srd_proto::pairing::Secret;
use srd_proto::server::{ErrorCode, FromServer, ToServer, sign_auth};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};

#[derive(Debug)]
pub enum Error {
    /// Trying again may help.
    Network(String),
    /// Trying again will not help.
    Refused(ErrorCode),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Network(e) => write!(f, "cannot reach the server: {e}"),
            Error::Refused(ErrorCode::EnrolmentRequired) => {
                f.write_str("this computer is not registered with the server, or the token expired")
            }
            Error::Refused(code) => write!(f, "the server refused: {code:?}"),
        }
    }
}

pub struct Connection(WebSocketStream<MaybeTlsStream<TcpStream>>);

/// True for addresses that never leave this computer.
pub fn is_loopback(server: &str) -> bool {
    let host = server.rsplit_once(':').map_or(server, |(h, _)| h);
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// The name a login is bound to: the address without its port.
fn server_name(server: &str) -> &str {
    match server.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => server,
    }
}

impl Connection {
    pub async fn open(
        server: &str,
        key: &SoftwareKey,
        enrol_token: Option<Secret>,
    ) -> Result<Self, Error> {
        // Unencrypted connections are only for a server on this computer.
        let scheme = if is_loopback(server) { "ws" } else { "wss" };
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let url = format!("{scheme}://{server}/v1/ws");
        let (ws, _) = connect_async_with_config(url, Some(config), true)
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        let mut connection = Self(ws);
        let FromServer::Challenge { nonce, .. } = connection.next().await? else {
            return Err(Error::Network("unexpected greeting".into()));
        };
        let auth = ToServer::Auth {
            public_key: key.public_key(),
            signature: sign_auth(key, server_name(server), &nonce),
            enrol_token,
        };
        connection.send(&auth).await?;
        Ok(connection)
    }

    pub async fn send(&mut self, message: &ToServer) -> Result<(), Error> {
        let text = serde_json::to_string(message).map_err(|e| Error::Network(e.to_string()))?;
        self.0
            .send(Message::text(text))
            .await
            .map_err(|e| Error::Network(e.to_string()))
    }

    pub async fn next(&mut self) -> Result<FromServer, Error> {
        loop {
            match self.0.next().await {
                Some(Ok(Message::Text(t))) => match serde_json::from_str(&t) {
                    Ok(FromServer::Error {
                        code:
                            code @ (ErrorCode::AuthFailed
                            | ErrorCode::EnrolmentRequired
                            | ErrorCode::ReplacedByNewConnection),
                        ..
                    }) => return Err(Error::Refused(code)),
                    Ok(m) => return Ok(m),
                    // A newer server may send messages we do not know.
                    Err(e) => tracing::debug!("ignored a server message: {e}"),
                },
                Some(Ok(Message::Close(_))) | None => {
                    return Err(Error::Network("connection closed".into()));
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(Error::Network(e.to_string())),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_goes_unencrypted() {
        for (server, name, local) in [
            ("srd.example.com", "srd.example.com", false),
            ("srd.example.com:8443", "srd.example.com", false),
            ("127.0.0.1:8080", "127.0.0.1", true),
            ("[::1]:8080", "[::1]", true),
            ("127.0.0.1.evil.com", "127.0.0.1.evil.com", false),
            ("localhost.evil.com:80", "localhost.evil.com", false),
        ] {
            assert_eq!(server_name(server), name);
            assert_eq!(is_loopback(server), local, "{server}");
        }
    }
}
