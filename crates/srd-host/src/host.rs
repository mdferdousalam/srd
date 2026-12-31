//! Ties the server connection, pairing and sessions together.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use srd_proto::bytes::Nonce;
use srd_proto::identity::{DeviceId, Identity, Peer};
use srd_proto::pairing::{
    LINK_LIFETIME_SECS, PairAccept, PairRequest, PairingLink, Permissions, Secret, pairing_code,
};
use srd_proto::server::{EndReason, FromServer, IceServer, Signal, ToServer};
use srd_proto::session::{Answer, Offer, ReplayGuard};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::net::{Connection, Error, is_loopback};
use crate::session::{Options, Session};
use crate::state::{Paired, State};
use crate::video::Source;
use crate::{clean_name, unix_now};

const MAX_RETRY: Duration = Duration::from_secs(60);
const PAIR_ATTEMPTS: u32 = 5;
const REFUSAL_PAUSE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HostEvent {
    /// A controller proved it saw the link. Someone here must now confirm it.
    PairRequested {
        name: String,
        code: String,
    },
    /// Two devices used the same link, so somebody else has seen it.
    PairCancelled {
        name: String,
    },
    SessionStarted {
        name: String,
    },
    SessionEnded {
        name: String,
    },
}

struct Pairing {
    secret: Secret,
    expires: Instant,
    attempts: u32,
    request: Option<PairRequest>,
}

struct Active {
    id: Nonce,
    device: DeviceId,
    name: String,
    candidates: mpsc::Sender<String>,
    permissions: watch::Sender<Permissions>,
}

#[derive(Default)]
struct Shared {
    connected: bool,
    to_server: Option<mpsc::Sender<ToServer>>,
    ice_servers: Vec<IceServer>,
    token_waiter: Option<oneshot::Sender<Secret>>,
    pairing: Option<Pairing>,
    active: Option<Active>,
    replay: ReplayGuard,
    /// When a refused offer was last written to the log.
    refused_at: Option<Instant>,
}

pub struct Host {
    pub state: State,
    source: Source,
    shared: Mutex<Shared>,
    events: broadcast::Sender<HostEvent>,
}

impl Host {
    pub fn new(state: State, source: Source) -> Arc<Self> {
        Arc::new(Self {
            state,
            source,
            shared: Mutex::default(),
            events: broadcast::channel(32).0,
        })
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HostEvent> {
        self.events.subscribe()
    }

    pub fn is_connected(&self) -> bool {
        self.shared().connected
    }

    /// Name of the controller that is connected now.
    pub fn viewer(&self) -> Option<String> {
        self.shared().active.as_ref().map(|a| a.name.clone())
    }

    /// Stays connected until the server refuses this device.
    pub async fn run(self: &Arc<Self>) -> Error {
        let mut retry = Duration::from_secs(1);
        loop {
            let started = Instant::now();
            let error = match self.serve().await {
                Ok(never) => match never {},
                Err(e) => e,
            };
            {
                let mut shared = self.shared();
                shared.connected = false;
                shared.to_server = None;
            }
            if matches!(error, Error::Refused(_)) {
                return error;
            }
            if started.elapsed() > MAX_RETRY {
                retry = Duration::from_secs(1);
            }
            tracing::warn!("{error}; trying again in {} s", retry.as_secs());
            tokio::time::sleep(retry).await;
            retry = (retry * 2).min(MAX_RETRY);
        }
    }

    async fn serve(self: &Arc<Self>) -> Result<std::convert::Infallible, Error> {
        let mut server =
            Connection::open(&self.state.settings.server, &self.state.key, None).await?;
        let (tx, mut outgoing) = mpsc::channel(64);
        self.shared().to_server = Some(tx);
        loop {
            tokio::select! {
                message = server.next() => {
                    let message = message?;
                    if matches!(message, FromServer::Ready { .. }) {
                        // Repeats what may have been missed while offline.
                        for device in self.state.removed() {
                            server.send(&ToServer::Revoke { device }).await?;
                        }
                        for (device, _) in self.state.paired() {
                            server.send(&ToServer::Allow { device }).await?;
                        }
                    }
                    self.handle(message);
                }
                Some(message) = outgoing.recv() => server.send(&message).await?,
                // A dead connection would otherwise go unnoticed.
                () = tokio::time::sleep(Duration::from_secs(25)) => {
                    server.send(&ToServer::GetIceServers).await?;
                }
            }
        }
    }

    fn to_server(&self, message: ToServer) {
        if let Some(tx) = &self.shared().to_server {
            let _ = tx.try_send(message);
        }
    }

    fn signal(&self, to: DeviceId, body: Signal) {
        self.to_server(ToServer::Signal { to, body });
    }

    fn handle(self: &Arc<Self>, message: FromServer) {
        match message {
            FromServer::Ready { ice_servers, .. } => {
                tracing::info!("connected to the server");
                let mut shared = self.shared();
                shared.connected = true;
                shared.ice_servers = ice_servers;
            }
            FromServer::IceServers { ice_servers } => self.shared().ice_servers = ice_servers,
            FromServer::EnrolToken { token } => {
                if let Some(waiter) = self.shared().token_waiter.take() {
                    let _ = waiter.send(token);
                }
            }
            FromServer::Signal { from, body } => self.on_signal(from, body),
            FromServer::Error { code, .. } => tracing::debug!("server error: {code:?}"),
            FromServer::Challenge { .. } | FromServer::Presence { .. } => {}
        }
    }

    fn on_signal(self: &Arc<Self>, from: DeviceId, body: Signal) {
        match body {
            Signal::PairRequest(request) => self.on_pair_request(from, request),
            Signal::Offer(offer) => self.on_offer(from, offer),
            Signal::Candidate {
                session_id,
                candidate,
            } => {
                if let Some(a) = &self.shared().active
                    && (a.id, a.device) == (session_id, from)
                {
                    let _ = a.candidates.try_send(candidate);
                }
            }
            Signal::End { session_id, .. } => {
                self.shared()
                    .active
                    .take_if(|a| (a.id, a.device) == (session_id, from));
            }
            // Only hosts send these.
            Signal::PairAccept(_) | Signal::PairReject | Signal::Answer(_) => {}
        }
    }

    // --- Pairing ---

    pub async fn start_pairing(&self) -> Result<PairingLink, String> {
        let (tx, rx) = oneshot::channel();
        {
            let mut shared = self.shared();
            if !shared.connected {
                return Err("not connected to the server".into());
            }
            shared.token_waiter = Some(tx);
            shared.pairing = None;
            // Nobody may watch the screen while it shows a pairing code.
            shared.active = None;
        }
        self.to_server(ToServer::CreateEnrolToken);
        let enrol_token = tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .map_err(|_| "the server did not answer; wait a minute and try again")?
            .map_err(|_| "replaced by a newer request")?;
        let secret = Secret::random();
        self.shared().pairing = Some(Pairing {
            secret,
            expires: Instant::now() + Duration::from_secs(LINK_LIFETIME_SECS),
            attempts: 0,
            request: None,
        });
        Ok(PairingLink {
            server: self.state.settings.server.clone(),
            host_key: self.state.key.public_key(),
            secret,
            enrol_token,
        })
    }

    fn on_pair_request(&self, from: DeviceId, mut request: PairRequest) {
        let (name, code) = {
            let mut shared = self.shared();
            let Some(pairing) = &mut shared.pairing else {
                return;
            };
            if pairing.expires < Instant::now() || pairing.attempts >= PAIR_ATTEMPTS {
                shared.pairing = None;
                return;
            }
            let host_key = self.state.key.public_key();
            if request.public_key.device_id() != from
                || request.verify(&pairing.secret, &host_key).is_err()
            {
                pairing.attempts += 1;
                self.state.audit("pair_proof_failed", Some(from), "");
                return;
            }
            if let Some(first) = &pairing.request {
                if first.public_key == request.public_key {
                    return;
                }
                let first = (first.public_key.device_id(), first.name.clone());
                shared.pairing = None;
                drop(shared);
                self.state.audit("pair_link_used_twice", Some(from), "");
                self.signal(first.0, Signal::PairReject);
                self.signal(from, Signal::PairReject);
                let _ = self.events.send(HostEvent::PairCancelled { name: first.1 });
                return;
            }
            request.name = clean_name(&request.name);
            let name = request.name.clone();
            let code = pairing_code(&host_key, &request.public_key);
            pairing.request = Some(request);
            (name, code)
        };
        let _ = self.events.send(HostEvent::PairRequested { name, code });
    }

    /// Called only after a person at this computer agreed.
    pub fn confirm_pairing(&self, permissions: Permissions) -> Result<String, String> {
        let pairing = self.shared().pairing.take();
        let (secret, request) = match pairing {
            Some(Pairing {
                secret,
                expires,
                request: Some(r),
                ..
            }) if expires > Instant::now() => (secret, r),
            _ => return Err("there is no pairing request, or it expired".into()),
        };
        let device = request.public_key.device_id();
        let peer = Peer {
            public_key: request.public_key,
            name: request.name.clone(),
        };
        self.state
            .save_paired(device, Paired { peer, permissions })
            .map_err(|e| format!("cannot save: {e}"))?;
        self.state
            .audit("paired", Some(device), &format!("{permissions:?}"));
        self.update_session(device, permissions);
        self.to_server(ToServer::Allow { device });
        let accept = PairAccept::new(
            &secret,
            &self.state.key.public_key(),
            &request.public_key,
            self.state.settings.name.clone(),
            permissions,
        );
        self.signal(device, Signal::PairAccept(accept));
        Ok(request.name)
    }

    pub fn reject_pairing(&self) {
        let pairing = self.shared().pairing.take();
        if let Some(Pairing {
            request: Some(r), ..
        }) = pairing
        {
            self.signal(r.public_key.device_id(), Signal::PairReject);
        }
    }

    pub fn set_permissions(
        &self,
        device: DeviceId,
        permissions: Permissions,
    ) -> Result<(), String> {
        let mut paired = self.state.find(device).ok_or("no such device")?;
        paired.permissions = permissions;
        self.state
            .save_paired(device, paired)
            .map_err(|e| e.to_string())?;
        self.state
            .audit("permissions", Some(device), &format!("{permissions:?}"));
        self.update_session(device, permissions);
        Ok(())
    }

    fn update_session(&self, device: DeviceId, permissions: Permissions) {
        if let Some(a) = &self.shared().active
            && a.device == device
        {
            let _ = a.permissions.send(permissions);
        }
    }

    /// Forgets a controller and ends its session immediately.
    pub fn revoke(&self, device: DeviceId) -> Result<(), String> {
        self.state.find(device).ok_or("no such device")?;
        self.state.remove(device).map_err(|e| e.to_string())?;
        self.shared().active.take_if(|a| a.device == device);
        self.to_server(ToServer::Revoke { device });
        self.state.audit("revoked", Some(device), "");
        Ok(())
    }

    // --- Sessions ---

    pub fn disconnect(&self) {
        // Dropping the sender ends the session.
        self.shared().active = None;
    }

    fn refuse(&self, to: DeviceId, session_id: Nonce, reason: EndReason) {
        self.signal(to, Signal::End { session_id, reason });
    }

    fn on_offer(self: &Arc<Self>, from: DeviceId, offer: Offer) {
        let session_id = offer.session_id;
        let (candidates, inbox) = mpsc::channel(64);
        let (paired, permissions, ice_servers) = {
            let mut shared = self.shared();
            // Read under the lock, so that a removal at the same moment is not missed.
            let Some(paired) = self.state.find(from) else {
                drop(shared);
                return self.refuse(from, session_id, EndReason::NotPaired);
            };
            let pairing = shared.pairing.as_ref();
            if pairing.is_some_and(|p| p.expires > Instant::now()) {
                drop(shared);
                return self.refuse(from, session_id, EndReason::Busy);
            }
            let me = self.state.key.device_id();
            let checked = offer.verify(&paired.peer.public_key, me, unix_now(), &mut shared.replay);
            if let Err(e) = checked {
                // A hostile server could otherwise fill the disk.
                let quiet = shared
                    .refused_at
                    .is_some_and(|t| t.elapsed() < REFUSAL_PAUSE);
                if !quiet {
                    shared.refused_at = Some(Instant::now());
                }
                drop(shared);
                if !quiet {
                    tracing::warn!("refused an offer: {e}");
                    self.state
                        .audit("offer_refused", Some(from), &e.to_string());
                }
                return self.refuse(from, session_id, EndReason::NotAllowed);
            }
            if paired.permissions == Permissions::default() {
                drop(shared);
                return self.refuse(from, session_id, EndReason::NotAllowed);
            }
            // The same controller may reconnect at once; others have to wait.
            if shared.active.as_ref().is_some_and(|a| a.device != from) {
                drop(shared);
                return self.refuse(from, session_id, EndReason::Busy);
            }
            let (sender, permissions) = watch::channel(paired.permissions);
            shared.active = Some(Active {
                id: session_id,
                device: from,
                name: paired.peer.name.clone(),
                candidates,
                permissions: sender,
            });
            (paired, permissions, shared.ice_servers.clone())
        };
        let options = Options {
            source: self.source,
            host_name: self.state.settings.name.clone(),
            permissions,
            audit: {
                let host = self.clone();
                Arc::new(move |event, detail| host.state.audit(event, Some(from), detail))
            },
            ice_servers,
            loopback: is_loopback(&self.state.settings.server),
        };
        let host = self.clone();
        tokio::spawn(async move {
            host.session(from, paired.peer.name, offer, options, inbox)
                .await
        });
    }

    async fn session(
        self: Arc<Self>,
        device: DeviceId,
        name: String,
        offer: Offer,
        options: Options,
        inbox: mpsc::Receiver<String>,
    ) {
        let session_id = offer.session_id;
        let reason = match Session::negotiate(options, &offer.sdp).await {
            Ok(session) => {
                let answer = Answer::sign(&self.state.key, device, &offer, session.answer.clone());
                self.signal(device, Signal::Answer(answer));
                self.state.audit("session_started", Some(device), "");
                let _ = self
                    .events
                    .send(HostEvent::SessionStarted { name: name.clone() });
                let reason = session.run(inbox).await;
                self.state
                    .audit("session_ended", Some(device), &format!("{reason:?}"));
                let _ = self.events.send(HostEvent::SessionEnded { name });
                reason
            }
            Err(e) => {
                tracing::error!("cannot start the session: {e}");
                EndReason::Failed
            }
        };
        self.shared().active.take_if(|a| a.id == session_id);
        self.refuse(device, session_id, reason);
    }
}
