//! Introduces paired devices to each other. It never sees screen contents or input.

mod store;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use srd_proto::MAX_MESSAGE;
use srd_proto::bytes::Nonce;
use srd_proto::identity::DeviceId;
use srd_proto::pairing::LINK_LIFETIME_SECS;
use srd_proto::server::{ErrorCode, FromServer, IceServer, Signal, ToServer, verify_auth};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::{interval, timeout};

pub use store::Store;

const MAX_CONNECTIONS: usize = 2000;
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const PING_INTERVAL: Duration = Duration::from_secs(20);
const IDLE_TIMEOUT: Duration = Duration::from_secs(50);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const QUEUE: usize = 128;
const TURN_LIFETIME_SECS: u64 = 600;

pub struct Config {
    /// The name devices connect to. Logins are bound to it.
    pub server_name: String,
    pub stun_urls: Vec<String>,
    pub turn_urls: Vec<String>,
    /// Shared with coturn (`static-auth-secret`).
    pub turn_secret: Option<String>,
}

struct Client {
    connection: u64,
    queue: mpsc::Sender<FromServer>,
}

struct App {
    config: Config,
    store: Store,
    online: Mutex<Online>,
    slots: Arc<Semaphore>,
}

#[derive(Default)]
struct Online {
    next: u64,
    clients: HashMap<DeviceId, Client>,
}

pub fn router(config: Config, store: Store) -> Router {
    let app = Arc::new(App {
        config,
        store,
        online: Mutex::default(),
        slots: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
    });
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/ws", get(upgrade))
        .layer(DefaultBodyLimit::max(MAX_MESSAGE))
        .with_state(app)
}

async fn upgrade(State(app): State<Arc<App>>, ws: WebSocketUpgrade) -> Response {
    let Ok(slot) = app.slots.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    ws.max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| serve(app, socket, slot))
}

async fn serve(app: Arc<App>, mut socket: WebSocket, _slot: OwnedSemaphorePermit) {
    let device = match timeout(AUTH_TIMEOUT, authenticate(&app, &mut socket)).await {
        Ok(Ok(device)) => device,
        Ok(Err(Some(code))) => {
            let _ = send(&mut socket, &error(code, None)).await;
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
        Ok(Err(None)) | Err(_) => return,
    };
    let (queue, inbox) = mpsc::channel(QUEUE);
    let connection = app.connect(device, queue);
    tracing::info!(%device, "online");
    run(&app, device, &mut socket, inbox).await;
    app.disconnect(device, connection);
    tracing::info!(%device, "offline");
}

/// `Err(None)` means the connection is already gone.
async fn authenticate(app: &App, socket: &mut WebSocket) -> Result<DeviceId, Option<ErrorCode>> {
    let nonce = Nonce::random();
    let server_name = app.config.server_name.clone();
    let challenge = FromServer::Challenge { nonce, server_name };
    send(socket, &challenge).await.map_err(|()| None)?;

    let text = loop {
        match socket.recv().await {
            Some(Ok(Message::Text(t))) => break t,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            _ => return Err(None),
        }
    };
    let Ok(ToServer::Auth {
        public_key,
        signature,
        enrol_token,
    }) = serde_json::from_str(&text)
    else {
        return Err(Some(ErrorCode::BadMessage));
    };
    verify_auth(&public_key, &app.config.server_name, &nonce, &signature)
        .map_err(|_| Some(ErrorCode::AuthFailed))?;
    match app
        .store
        .admit(&public_key, enrol_token.as_ref(), unix_now())
    {
        Ok(true) => Ok(public_key.device_id()),
        Ok(false) => Err(Some(ErrorCode::EnrolmentRequired)),
        Err(e) => Err(Some(internal(&e))),
    }
}

async fn run(
    app: &App,
    device: DeviceId,
    socket: &mut WebSocket,
    mut inbox: mpsc::Receiver<FromServer>,
) {
    let mut all = Bucket::new(60.0, 20.0);
    let mut pairing = Bucket::new(5.0, 5.0 / 60.0);
    let mut ping = interval(PING_INTERVAL);
    let mut last_heard = Instant::now();
    loop {
        tokio::select! {
            message = socket.recv() => {
                let Some(Ok(message)) = message else { return };
                last_heard = Instant::now();
                let text = match message {
                    Message::Text(t) => t,
                    Message::Ping(_) | Message::Pong(_) => continue,
                    Message::Binary(_) | Message::Close(_) => return,
                };
                let reply = if !all.take() {
                    Some(error(ErrorCode::RateLimited, None))
                } else {
                    match serde_json::from_str(&text) {
                        Ok(m) => handle(app, device, m, &mut pairing),
                        Err(_) => Some(error(ErrorCode::BadMessage, None)),
                    }
                };
                if let Some(reply) = reply
                    && send(socket, &reply).await.is_err()
                {
                    return;
                }
            }
            message = inbox.recv() => {
                // The queue closes when the same device connects again.
                let Some(message) = message else {
                    let _ = send(socket, &error(ErrorCode::ReplacedByNewConnection, None)).await;
                    let _ = socket
                        .send(Message::Close(Some(CloseFrame { code: 4000, reason: "replaced".into() })))
                        .await;
                    return;
                };
                if send(socket, &message).await.is_err() {
                    return;
                }
            }
            _ = ping.tick() => {
                // `srd-server remove` may have run meanwhile.
                if !app.store.is_registered(device).unwrap_or(true) {
                    let _ = send(socket, &error(ErrorCode::EnrolmentRequired, None)).await;
                    return;
                }
                if last_heard.elapsed() > IDLE_TIMEOUT
                    || socket.send(Message::Ping(Vec::new().into())).await.is_err()
                {
                    return;
                }
            }
        }
    }
}

fn handle(
    app: &App,
    device: DeviceId,
    message: ToServer,
    pairing: &mut Bucket,
) -> Option<FromServer> {
    let result = match message {
        ToServer::Auth { .. } => return Some(error(ErrorCode::BadMessage, None)),
        ToServer::Allow { device: peer } => app.allow(device, peer).map(|()| None),
        ToServer::Revoke { device: peer } => app.revoke(device, peer).map(|()| None),
        ToServer::Signal { to, body } => app.signal(device, to, body, pairing),
        ToServer::CreateEnrolToken => {
            if !pairing.take() {
                return Some(error(ErrorCode::RateLimited, None));
            }
            app.store
                .invite(device, unix_now(), LINK_LIFETIME_SECS)
                .map(|token| {
                    Some(match token {
                        Some(token) => FromServer::EnrolToken { token },
                        None => error(ErrorCode::EnrolmentRequired, None),
                    })
                })
        }
        ToServer::GetIceServers => Ok(Some(FromServer::IceServers {
            ice_servers: app.ice_servers(device),
        })),
    };
    result.unwrap_or_else(|e| Some(error(internal(&e), None)))
}

impl App {
    fn online(&self) -> MutexGuard<'_, Online> {
        self.online.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues a message. A device too slow to keep up loses messages, not memory.
    fn deliver(&self, to: DeviceId, message: FromServer) -> bool {
        self.online()
            .clients
            .get(&to)
            .is_some_and(|c| c.queue.try_send(message).is_ok())
    }

    fn connect(&self, device: DeviceId, queue: mpsc::Sender<FromServer>) -> u64 {
        let peers = self.store.mutual_peers(device).unwrap_or_else(|e| {
            internal(&e);
            Vec::new()
        });
        let connection = {
            let mut online = self.online();
            online.next += 1;
            let connection = online.next;
            let ready = FromServer::Ready {
                online: peers
                    .iter()
                    .copied()
                    .filter(|p| online.clients.contains_key(p))
                    .collect(),
                ice_servers: self.ice_servers(device),
            };
            let _ = queue.try_send(ready);
            // Dropping the old queue closes the old connection.
            online.clients.insert(device, Client { connection, queue });
            connection
        };
        self.announce(device, &peers, true);
        connection
    }

    fn disconnect(&self, device: DeviceId, connection: u64) {
        {
            let mut online = self.online();
            if online.clients.get(&device).map(|c| c.connection) != Some(connection) {
                return; // A newer connection took over.
            }
            online.clients.remove(&device);
        }
        let peers = self.store.mutual_peers(device).unwrap_or_default();
        self.announce(device, &peers, false);
    }

    fn announce(&self, device: DeviceId, peers: &[DeviceId], online: bool) {
        for peer in peers {
            self.deliver(*peer, FromServer::Presence { device, online });
        }
    }

    fn is_online(&self, device: DeviceId) -> bool {
        self.online().clients.contains_key(&device)
    }

    fn allow(&self, device: DeviceId, peer: DeviceId) -> rusqlite::Result<()> {
        let before = self.store.mutual(device, peer)?;
        self.store.allow(device, peer)?;
        if !before && self.store.mutual(device, peer)? {
            for (to, about) in [(device, peer), (peer, device)] {
                let online = self.is_online(about);
                self.deliver(
                    to,
                    FromServer::Presence {
                        device: about,
                        online,
                    },
                );
            }
        }
        Ok(())
    }

    fn revoke(&self, device: DeviceId, peer: DeviceId) -> rusqlite::Result<()> {
        let before = self.store.mutual(device, peer)?;
        self.store.revoke(device, peer)?;
        if before {
            self.announce(device, &[peer], false);
        }
        Ok(())
    }

    fn signal(
        &self,
        from: DeviceId,
        to: DeviceId,
        body: Signal,
        pairing: &mut Bucket,
    ) -> rusqlite::Result<Option<FromServer>> {
        // Devices that are not paired yet may only exchange pairing messages.
        let is_pairing = matches!(
            body,
            Signal::PairRequest(_) | Signal::PairAccept(_) | Signal::PairReject
        );
        if is_pairing && !pairing.take() {
            return Ok(Some(error(ErrorCode::RateLimited, Some(to))));
        }
        let permitted = is_pairing || self.store.mutual(from, to)?;
        // One answer for "offline", "unknown" and "not paired" reveals nothing.
        if permitted && self.deliver(to, FromServer::Signal { from, body }) {
            Ok(None)
        } else {
            Ok(Some(error(ErrorCode::PeerUnavailable, Some(to))))
        }
    }

    fn ice_servers(&self, device: DeviceId) -> Vec<IceServer> {
        let mut servers = Vec::new();
        if !self.config.stun_urls.is_empty() {
            servers.push(IceServer {
                urls: self.config.stun_urls.clone(),
                username: None,
                credential: None,
            });
        }
        if let Some(secret) = &self.config.turn_secret
            && !self.config.turn_urls.is_empty()
        {
            let (username, credential) =
                turn_credentials(secret, device, unix_now() + TURN_LIFETIME_SECS);
            servers.push(IceServer {
                urls: self.config.turn_urls.clone(),
                username: Some(username),
                credential: Some(credential),
            });
        }
        servers
    }
}

/// coturn's `use-auth-secret` scheme. It requires HMAC-SHA1.
fn turn_credentials(secret: &str, device: DeviceId, expires: u64) -> (String, String) {
    let username = format!("{expires}:{device}");
    let mut mac =
        Hmac::<Sha1>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(username.as_bytes());
    let credential = STANDARD.encode(mac.finalize().into_bytes());
    (username, credential)
}

struct Bucket {
    capacity: f64,
    per_second: f64,
    level: f64,
    updated: Instant,
}

impl Bucket {
    fn new(capacity: f64, per_second: f64) -> Self {
        Self {
            capacity,
            per_second,
            level: capacity,
            updated: Instant::now(),
        }
    }

    fn take(&mut self) -> bool {
        let refill = self.updated.elapsed().as_secs_f64() * self.per_second;
        self.level = (self.level + refill).min(self.capacity);
        self.updated = Instant::now();
        let ok = self.level >= 1.0;
        if ok {
            self.level -= 1.0;
        }
        ok
    }
}

async fn send(socket: &mut WebSocket, message: &FromServer) -> Result<(), ()> {
    let text = serde_json::to_string(message).map_err(|_| ())?;
    timeout(SEND_TIMEOUT, socket.send(Message::Text(text.into())))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}

fn error(code: ErrorCode, device: Option<DeviceId>) -> FromServer {
    FromServer::Error { code, device }
}

fn internal(e: &rusqlite::Error) -> ErrorCode {
    tracing::error!("database: {e}");
    ErrorCode::Internal
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
