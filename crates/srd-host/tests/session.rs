//! A real server, a real host with a test picture, and a scripted controller.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use srd_host::host::{Host, HostEvent};
use srd_host::ipc::{self, Client, Request, Response};
use srd_host::state::{Settings, State};
use srd_host::video::Source;
use srd_proto::bytes::Bytes;
use srd_proto::identity::{DeviceId, Identity, PublicKey, SoftwareKey};
use srd_proto::pairing::{PairRequest, PairingLink, Permissions, Secret, pairing_code};
use srd_proto::peer::{Action, FromHost, PowerOp, Reply, ToHost};
use srd_proto::server::{EndReason, FromServer, Signal, ToServer, sign_auth};
use srd_proto::session::Offer;
use srd_server::{Config, Store, router, unix_now};
use str0m::change::SdpAnswer;
use str0m::channel::ChannelId;
use str0m::media::{Direction, MediaKind};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const WAIT: Duration = Duration::from_secs(20);

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        // Unix socket paths must stay short.
        let base = if cfg!(unix) {
            "/tmp".into()
        } else {
            std::env::temp_dir()
        };
        Self(base.join(format!("srd-{}", Bytes::<6>::random())))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct World {
    address: String,
    host: Arc<Host>,
    folder: Folder,
}

impl World {
    async fn start() -> Self {
        let store = Store::in_memory().unwrap();
        let token = store.create_token(unix_now(), 60).unwrap();
        let config = Config {
            server_name: "127.0.0.1".into(),
            stun_urls: vec![],
            turn_urls: vec![],
            turn_secret: None,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(listener, router(config, store)).await });

        let folder = Folder::new();
        let settings = Settings {
            server: address.clone(),
            name: "Desk".into(),
        };
        State::create(&folder.0, &settings).unwrap();
        let state = State::load(&folder.0).unwrap();
        srd_host::register(&state, token).await.unwrap();
        let host = Host::new(state, Source::Test);
        ipc::listen(host.clone(), &folder.0).await.unwrap();
        let running = host.clone();
        tokio::spawn(async move { running.run().await });
        until(|| host.is_connected()).await;
        Self {
            address,
            host,
            folder,
        }
    }

    async fn pair(&self, permissions: Permissions) -> Controller {
        let mut local = Client::connect(&self.folder.0).await.unwrap();
        let Response::Link { link } = local.ask(&Request::Pair).await.unwrap() else {
            panic!("no link")
        };
        let link = PairingLink::parse(&link).unwrap();
        let mut c = Controller::join(&self.address, link.enrol_token, link.host_key).await;
        let host = link.host_key.device_id();
        c.send(ToServer::Allow { device: host }).await;
        let request = PairRequest::new(&link, c.key.public_key(), "Phone\u{7}".into());
        c.signal(Signal::PairRequest(request)).await;
        loop {
            if let Response::Event(HostEvent::PairRequested { name, code }) =
                local.next().await.unwrap()
            {
                assert_eq!(code, pairing_code(&link.host_key, &c.key.public_key()));
                assert_eq!(name, "Phone", "control characters are removed");
                break;
            }
        }
        assert!(
            self.host.state.paired().is_empty(),
            "nothing happens before confirmation"
        );
        let answer = local.ask(&Request::Confirm { permissions }).await.unwrap();
        assert!(matches!(answer, Response::Paired { .. }), "{answer:?}");
        match c.next_signal().await {
            Signal::PairAccept(a) => a.verify(&link, &c.key.public_key()).unwrap(),
            other => panic!("{other:?}"),
        }
        c
    }
}

async fn until(mut done: impl FnMut() -> bool) {
    let end = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < end, "timed out");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

struct Controller {
    key: SoftwareKey,
    host_key: PublicKey,
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl Controller {
    async fn join(address: &str, token: Secret, host_key: PublicKey) -> Self {
        let (ws, _) = connect_async(format!("ws://{address}/v1/ws"))
            .await
            .unwrap();
        let mut c = Self {
            key: SoftwareKey::generate(),
            host_key,
            ws,
        };
        let FromServer::Challenge { nonce, .. } = c.next().await else {
            panic!()
        };
        c.send(ToServer::Auth {
            public_key: c.key.public_key(),
            signature: sign_auth(&c.key, "127.0.0.1", &nonce),
            enrol_token: Some(token),
        })
        .await;
        assert!(matches!(c.next().await, FromServer::Ready { .. }));
        c
    }

    fn host(&self) -> DeviceId {
        self.host_key.device_id()
    }

    async fn send(&mut self, m: ToServer) {
        let text = serde_json::to_string(&m).unwrap();
        self.ws.send(Message::text(text)).await.unwrap();
    }

    async fn signal(&mut self, body: Signal) {
        let to = self.host();
        self.send(ToServer::Signal { to, body }).await;
    }

    async fn next(&mut self) -> FromServer {
        loop {
            let m = timeout(WAIT, self.ws.next()).await.expect("timed out");
            if let Message::Text(t) = m.expect("closed").unwrap() {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }

    async fn next_signal(&mut self) -> Signal {
        loop {
            if let FromServer::Signal { body, .. } = self.next().await {
                return body;
            }
        }
    }

    async fn expect_end(&mut self, want: EndReason) {
        match self.next_signal().await {
            Signal::End { reason, .. } => assert_eq!(reason, want),
            other => panic!("expected {want:?}, got {other:?}"),
        }
    }

    async fn connect(&mut self) -> Peer {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut rtc = Rtc::builder().build(Instant::now());
        let local = socket.local_addr().unwrap();
        rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
        let mut change = rtc.sdp_api();
        change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
        change.add_channel("control".into());
        change.add_channel("input".into());
        let (sdp, pending) = change.apply().unwrap();
        let offer = Offer::sign(&self.key, self.host(), sdp.to_sdp_string(), unix_now());
        self.signal(Signal::Offer(offer.clone())).await;
        let answer = match self.next_signal().await {
            Signal::Answer(a) => a,
            other => panic!("expected an answer, got {other:?}"),
        };
        answer
            .verify(&self.host_key, self.key.device_id(), &offer)
            .unwrap();
        let sdp = SdpAnswer::from_sdp_string(&answer.sdp).unwrap();
        rtc.sdp_api().accept_answer(pending, sdp).unwrap();
        Peer {
            rtc,
            socket,
            channels: HashMap::new(),
            frames: 0,
            inbox: Vec::new(),
        }
    }
}

struct Peer {
    rtc: Rtc,
    socket: UdpSocket,
    channels: HashMap<String, ChannelId>,
    frames: usize,
    inbox: Vec<FromHost>,
}

impl Peer {
    /// Runs the connection until `done`.
    async fn run(&mut self, mut done: impl FnMut(&mut Self) -> bool) {
        let end = Instant::now() + WAIT;
        let mut buf = vec![0; 2000];
        while !done(self) {
            assert!(
                Instant::now() < end,
                "timed out; {} frames, {:?}",
                self.frames,
                self.inbox
            );
            let deadline = match self.rtc.poll_output().unwrap() {
                Output::Transmit(t) => {
                    let _ = self.socket.send_to(&t.contents, t.destination).await;
                    continue;
                }
                Output::Event(e) => {
                    match e {
                        Event::ChannelOpen(id, label) => {
                            self.channels.insert(label, id);
                        }
                        Event::ChannelData(d) => {
                            self.inbox.push(serde_json::from_slice(&d.data).unwrap());
                        }
                        Event::MediaData(_) => self.frames += 1,
                        _ => {}
                    }
                    continue;
                }
                Output::Timeout(t) => t,
            };
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));
            let input = match timeout(wait, self.socket.recv_from(&mut buf)).await {
                Ok(Ok((n, source))) => {
                    let destination = self.socket.local_addr().unwrap();
                    let contents = buf[..n].try_into().unwrap();
                    let proto = Protocol::Udp;
                    let receive = Receive {
                        proto,
                        source,
                        destination,
                        contents,
                    };
                    Input::Receive(Instant::now(), receive)
                }
                _ => Input::Timeout(Instant::now()),
            };
            self.rtc.handle_input(input).unwrap();
        }
    }

    fn send(&mut self, m: &ToHost) {
        let id = self.channels["control"];
        let data = serde_json::to_vec(m).unwrap();
        assert!(self.rtc.channel(id).unwrap().write(false, &data).unwrap());
    }

    async fn hello(&mut self) -> FromHost {
        self.run(|p| p.channels.contains_key("control")).await;
        self.send(&ToHost::Hello {
            min_version: 1,
            max_version: 1,
        });
        self.run(|p| !p.inbox.is_empty()).await;
        self.inbox.remove(0)
    }

    async fn ask(&mut self, action: Action) -> Reply {
        self.send(&ToHost::Request { id: 7, action });
        self.run(|p| {
            p.inbox
                .iter()
                .any(|m| matches!(m, FromHost::Response { .. }))
        })
        .await;
        let i = self
            .inbox
            .iter()
            .position(|m| matches!(m, FromHost::Response { .. }));
        match self.inbox.remove(i.unwrap()) {
            FromHost::Response { id: 7, result } => result,
            other => panic!("{other:?}"),
        }
    }
}

fn view_only() -> Permissions {
    Permissions {
        view: true,
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn pairs_streams_checks_permissions_and_revokes() {
    let world = World::start().await;
    let mut phone = world.pair(view_only()).await;

    let mut peer = phone.connect().await;
    let FromHost::Hello {
        name,
        permissions,
        displays,
        ..
    } = peer.hello().await
    else {
        panic!("no greeting")
    };
    assert_eq!(
        (name.as_str(), permissions, displays.len()),
        ("Desk", view_only(), 1)
    );
    peer.run(|p| p.frames >= 15).await;
    assert_eq!(world.host.viewer().as_deref(), Some("Phone"));

    assert!(matches!(peer.ask(Action::Stats).await, Reply::Stats(_)));
    let restart = || Action::Power {
        op: PowerOp::Restart,
    };
    assert_eq!(peer.ask(restart()).await, Reply::NotAllowed);
    assert_eq!(
        peer.ask(Action::Kill {
            pid: 1,
            start_time: 0
        })
        .await,
        Reply::NotAllowed
    );

    // A change on the host applies to the running session.
    let id = phone.key.device_id();
    let more = Permissions {
        power: true,
        ..view_only()
    };
    world.host.set_permissions(id, more).unwrap();
    peer.run(|p| {
        p.inbox
            .iter()
            .any(|m| matches!(m, FromHost::Hello { permissions, .. } if permissions.power))
    })
    .await;
    peer.inbox.clear();
    // Test mode refuses to really restart this computer.
    assert!(matches!(peer.ask(restart()).await, Reply::Failed { .. }));

    world.host.revoke(id).unwrap();
    until(|| world.host.viewer().is_none()).await;
    let closed = FromHost::Goodbye {
        reason: EndReason::Closed,
    };
    peer.run(|p| p.inbox.contains(&closed)).await;

    let path = world.folder.0.join("audit.log");
    let read = || std::fs::read_to_string(&path).unwrap();
    until(|| read().contains("session_ended")).await;
    let log = read();
    for event in [
        "paired",
        "session_started",
        "permissions",
        "revoked",
        "session_ended",
    ] {
        assert!(
            log.contains(&format!("\"event\":\"{event}\"")),
            "{event} missing: {log}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_forged_replayed_and_unpermitted_offers() {
    let world = World::start().await;
    let mut phone = world.pair(view_only()).await;
    let host = phone.host();

    // The server or anyone else swaps the SDP.
    let mut forged = Offer::sign(&phone.key, host, "v=0".into(), unix_now());
    forged.sdp = "v=0 attacker".into();
    phone.signal(Signal::Offer(forged)).await;
    phone.expect_end(EndReason::NotAllowed).await;

    // Signed by someone else's key.
    let other = SoftwareKey::generate();
    let offer = Offer::sign(&other, host, "v=0".into(), unix_now());
    phone.signal(Signal::Offer(offer)).await;
    phone.expect_end(EndReason::NotAllowed).await;

    // Valid, but the SDP is nonsense. Sending it again must hit the replay check.
    let offer = Offer::sign(&phone.key, host, "nonsense".into(), unix_now());
    phone.signal(Signal::Offer(offer.clone())).await;
    phone.expect_end(EndReason::Failed).await;
    phone.signal(Signal::Offer(offer)).await;
    phone.expect_end(EndReason::NotAllowed).await;

    // No permissions means no session.
    let id = phone.key.device_id();
    world
        .host
        .set_permissions(id, Permissions::default())
        .unwrap();
    let offer = Offer::sign(&phone.key, host, "v=0".into(), unix_now());
    phone.signal(Signal::Offer(offer)).await;
    phone.expect_end(EndReason::NotAllowed).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_pairing_proof_never_reaches_the_user() {
    let world = World::start().await;
    let link = world.host.start_pairing().await.unwrap();
    let mut events = world.host.subscribe();
    let mut evil = Controller::join(&world.address, link.enrol_token, link.host_key).await;

    let guess = PairingLink {
        secret: Secret::random(),
        ..link.clone()
    };
    let request = PairRequest::new(&guess, evil.key.public_key(), "Evil".into());
    evil.signal(Signal::PairRequest(request)).await;
    let quiet = timeout(Duration::from_millis(500), events.recv()).await;
    assert!(quiet.is_err(), "{quiet:?}");
    assert!(world.host.confirm_pairing(view_only()).is_err());
    assert!(world.host.state.paired().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_stops_sessions_and_a_link_used_twice() {
    let world = World::start().await;
    let mut phone = world.pair(view_only()).await;
    let mut peer = phone.connect().await;
    peer.hello().await;

    // Someone who watches could read the code, so watching stops.
    let link = world.host.start_pairing().await.unwrap();
    until(|| world.host.viewer().is_none()).await;
    phone.expect_end(EndReason::Closed).await;
    let offer = Offer::sign(&phone.key, phone.host(), "v=0".into(), unix_now());
    phone.signal(Signal::Offer(offer)).await;
    phone.expect_end(EndReason::Busy).await;

    let mut events = world.host.subscribe();
    let mut tablet = Controller::join(&world.address, link.enrol_token, link.host_key).await;
    for c in [&mut tablet, &mut phone] {
        let request = PairRequest::new(&link, c.key.public_key(), "Tablet".into());
        c.signal(Signal::PairRequest(request)).await;
        timeout(WAIT, events.recv()).await.unwrap().unwrap();
    }
    assert!(matches!(tablet.next_signal().await, Signal::PairReject));
    assert!(world.host.confirm_pairing(view_only()).is_err());
}
