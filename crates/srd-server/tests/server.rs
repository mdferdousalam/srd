//! Real WebSocket clients against a real server.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use srd_proto::bytes::{Bytes, Nonce};
use srd_proto::identity::{DeviceId, Identity, SoftwareKey};
use srd_proto::pairing::Secret;
use srd_proto::server::{EndReason, ErrorCode, FromServer, Signal, ToServer, sign_auth};
use srd_server::{Config, Store, router, unix_now};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const NAME: &str = "srd.test";

struct Device {
    key: SoftwareKey,
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

/// Starts a server and returns its URL with `tokens` enrolment tokens.
async fn server(tokens: usize) -> (String, Vec<Secret>) {
    let store = Store::in_memory().unwrap();
    let tokens = (0..tokens)
        .map(|_| store.create_token(unix_now(), 60).unwrap())
        .collect();
    let config = Config {
        server_name: NAME.into(),
        stun_urls: vec![],
        turn_urls: vec!["turn:srd.test".into()],
        turn_secret: Some("secret".into()),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/ws", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(config, store)).await });
    (url, tokens)
}

impl Device {
    async fn login(url: &str, key: SoftwareKey, name: &str, token: Option<Secret>) -> Self {
        let (ws, _) = connect_async(url).await.unwrap();
        let mut d = Self { key, ws };
        let FromServer::Challenge { nonce, .. } = d.next().await else {
            panic!("expected a challenge")
        };
        d.send(ToServer::Auth {
            public_key: d.key.public_key(),
            signature: sign_auth(&d.key, name, &nonce),
            enrol_token: token,
        })
        .await;
        d
    }

    async fn join(url: &str, token: Secret) -> Self {
        let mut d = Self::login(url, SoftwareKey::generate(), NAME, Some(token)).await;
        assert!(matches!(d.next().await, FromServer::Ready { .. }));
        d
    }

    fn id(&self) -> DeviceId {
        self.key.device_id()
    }

    async fn send(&mut self, m: ToServer) {
        let text = serde_json::to_string(&m).unwrap();
        self.ws.send(Message::text(text)).await.unwrap();
    }

    async fn next(&mut self) -> FromServer {
        loop {
            let m = timeout(Duration::from_secs(5), self.ws.next()).await;
            if let Message::Text(t) = m.expect("timed out").expect("closed").unwrap() {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }

    async fn expect_error(&mut self, want: ErrorCode) {
        match self.next().await {
            FromServer::Error { code, .. } => assert_eq!(code, want),
            other => panic!("expected {want:?}, got {other:?}"),
        }
    }

    async fn expect_presence(&mut self, who: DeviceId, want: bool) {
        match self.next().await {
            FromServer::Presence { device, online } => assert_eq!((device, online), (who, want)),
            other => panic!("expected presence, got {other:?}"),
        }
    }
}

fn end() -> Signal {
    Signal::End {
        session_id: Nonce::random(),
        reason: EndReason::Closed,
    }
}

async fn pair(a: &mut Device, b: &mut Device) {
    a.send(ToServer::Allow { device: b.id() }).await;
    b.send(ToServer::Allow { device: a.id() }).await;
    a.expect_presence(b.id(), true).await;
    b.expect_presence(a.id(), true).await;
}

#[tokio::test]
async fn login_needs_a_token_once_and_a_valid_signature() {
    let (url, tokens) = server(1).await;
    let secret = SoftwareKey::generate().secret();
    let key = || SoftwareKey::from_secret(&secret).unwrap();

    let mut d = Device::login(&url, key(), NAME, None).await;
    d.expect_error(ErrorCode::EnrolmentRequired).await;
    // A login meant for another server must not work here, or use up the token.
    let mut d = Device::login(&url, key(), "evil.test", Some(tokens[0])).await;
    d.expect_error(ErrorCode::AuthFailed).await;

    let mut d = Device::login(&url, key(), NAME, Some(tokens[0])).await;
    let FromServer::Ready { ice_servers, .. } = d.next().await else {
        panic!("not ready")
    };
    let user = ice_servers[0].username.as_ref().unwrap();
    let expires: u64 = user.split(':').next().unwrap().parse().unwrap();
    assert!(expires > unix_now() && expires <= unix_now() + 600);

    let mut again = Device::login(&url, key(), NAME, None).await;
    assert!(matches!(again.next().await, FromServer::Ready { .. }));
    d.expect_error(ErrorCode::ReplacedByNewConnection).await;
}

#[tokio::test]
async fn signals_pass_only_between_paired_devices() {
    let (url, t) = server(3).await;
    let mut host = Device::join(&url, t[0]).await;
    let mut phone = Device::join(&url, t[1]).await;
    let mut stranger = Device::join(&url, t[2]).await;
    pair(&mut host, &mut phone).await;

    let to = host.id();
    phone.send(ToServer::Signal { to, body: end() }).await;
    match host.next().await {
        FromServer::Signal { from, .. } => assert_eq!(from, phone.id()),
        other => panic!("{other:?}"),
    }

    // One-sided permission is not enough, and looks the same as an unknown device.
    stranger.send(ToServer::Allow { device: to }).await;
    stranger.send(ToServer::Signal { to, body: end() }).await;
    stranger.expect_error(ErrorCode::PeerUnavailable).await;
    let to = Bytes([9; 32]);
    stranger.send(ToServer::Signal { to, body: end() }).await;
    stranger.expect_error(ErrorCode::PeerUnavailable).await;

    // Pairing messages are the exception, and are limited.
    let to = host.id();
    for _ in 0..5 {
        let body = Signal::PairReject;
        stranger.send(ToServer::Signal { to, body }).await;
        assert!(matches!(host.next().await, FromServer::Signal { .. }));
    }
    let body = Signal::PairReject;
    stranger.send(ToServer::Signal { to, body }).await;
    stranger.expect_error(ErrorCode::RateLimited).await;
}

#[tokio::test]
async fn presence_and_revocation() {
    let (url, t) = server(2).await;
    let mut host = Device::join(&url, t[0]).await;
    let mut phone = Device::join(&url, t[1]).await;
    pair(&mut host, &mut phone).await;

    let device = phone.id();
    host.send(ToServer::Revoke { device }).await;
    phone.expect_presence(host.id(), false).await;
    let to = host.id();
    phone.send(ToServer::Signal { to, body: end() }).await;
    phone.expect_error(ErrorCode::PeerUnavailable).await;

    host.send(ToServer::Allow { device }).await;
    phone.expect_presence(host.id(), true).await;
    host.expect_presence(phone.id(), true).await;
    phone.ws.close(None).await.unwrap();
    host.expect_presence(device, false).await;
}

#[tokio::test]
async fn an_enrolled_device_can_invite_another() {
    let (url, t) = server(1).await;
    let mut host = Device::join(&url, t[0]).await;
    host.send(ToServer::CreateEnrolToken).await;
    let FromServer::EnrolToken { token } = host.next().await else {
        panic!("no token")
    };
    Device::join(&url, token).await;
}

#[tokio::test]
async fn survives_garbage_and_floods() {
    let (url, t) = server(1).await;
    let mut d = Device::join(&url, t[0]).await;
    d.ws.send(Message::text("{\"type\":\"nope\"}"))
        .await
        .unwrap();
    d.expect_error(ErrorCode::BadMessage).await;
    for _ in 0..80 {
        d.send(ToServer::GetIceServers).await;
    }
    let mut limited = false;
    for _ in 0..80 {
        limited |= matches!(
            d.next().await,
            FromServer::Error {
                code: ErrorCode::RateLimited,
                ..
            }
        );
    }
    assert!(limited);
}
