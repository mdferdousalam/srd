//! One connected controller: the WebRTC event loop and permission checks.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use srd_proto::pairing::Permissions;
use srd_proto::peer::{
    Action, Clipboard, FromHost, InputEvent, MAX_CLIPBOARD, PointerMove, Reply, ToHost, channel,
};
use srd_proto::server::{EndReason, IceServer};
use srd_proto::{MAX_MESSAGE, PROTOCOL_VERSION};
use str0m::bwe::{Bitrate, BweKind};
use str0m::change::SdpOffer;
use str0m::channel::{ChannelData, ChannelId};
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{Extension, ExtensionMap};
use str0m::{Candidate, Event, IceConnectionState, Input as RtcInput, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::task::AbortHandle;
use tokio::time::{interval, sleep_until};

use crate::input::Input;
use crate::manage;
use crate::stun;
use crate::video::{Encoded, MAX_BITRATE, Pipeline, START_BITRATE, Source, displays};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Without a ping for this long, held keys are released.
const PING_RELEASE: Duration = Duration::from_secs(3);
/// Without a ping for this long, the session ends.
const PING_TIMEOUT: Duration = Duration::from_secs(20);

/// Writes an event and its details to the local log.
pub type Audit = Arc<dyn Fn(&str, &str) + Send + Sync>;

pub struct Options {
    pub source: Source,
    pub host_name: String,
    /// Always holds the newest permissions. Closes when the session must end.
    pub permissions: watch::Receiver<Permissions>,
    /// Records an event in the local log.
    pub audit: Audit,
    pub ice_servers: Vec<IceServer>,
    /// Use only this computer's internal address. For tests.
    pub loopback: bool,
}

/// Management requests that may run at the same time.
const MAX_REQUESTS: usize = 4;
/// Changing the display restarts capture, so it cannot be done constantly.
const DISPLAY_PAUSE: Duration = Duration::from_millis(250);

type AnyError = Box<dyn std::error::Error + Send + Sync>;

/// A negotiated session, ready to run.
pub struct Session {
    options: Options,
    rtc: Rtc,
    sockets: Sockets,
    pub answer: String,
}

impl Session {
    pub async fn negotiate(options: Options, offer: &str) -> Result<Self, AnyError> {
        let offer = SdpOffer::from_sdp_string(offer)?;
        let mut extensions = ExtensionMap::standard();
        extensions.set(5, Extension::PlayoutDelay);
        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_h264(true)
            .set_extension_map(extensions)
            .enable_bwe(Some(Bitrate::bps(START_BITRATE.into())))
            .build(Instant::now());
        let (sockets, candidates) = Sockets::open(&options).await?;
        for c in candidates {
            rtc.add_local_candidate(c);
        }
        let answer = rtc.sdp_api().accept_offer(offer)?.to_sdp_string();
        Ok(Self {
            options,
            rtc,
            sockets,
            answer,
        })
    }

    pub async fn run(self, candidates: mpsc::Receiver<String>) -> EndReason {
        let mut run = Running::new(self);
        let reason = match run.run(candidates).await {
            Ok(reason) => reason,
            Err(e) => {
                tracing::error!("session failed: {e}");
                EndReason::Failed
            }
        };
        run.say_goodbye(reason).await;
        reason
    }
}

struct Packet {
    to: SocketAddr,
    from: SocketAddr,
    data: Vec<u8>,
}

/// One UDP socket for each network address, all feeding one queue.
struct Sockets {
    sockets: HashMap<SocketAddr, Arc<UdpSocket>>,
    readers: Vec<AbortHandle>,
    packets: mpsc::Receiver<Packet>,
}

impl Sockets {
    async fn open(options: &Options) -> Result<(Self, Vec<Candidate>), AnyError> {
        let addresses: Vec<IpAddr> = if options.loopback {
            vec![Ipv4Addr::LOCALHOST.into()]
        } else {
            if_addrs::get_if_addrs()?
                .iter()
                .filter(|i| !i.is_loopback() && !i.is_link_local())
                .map(if_addrs::Interface::ip)
                .take(8)
                .collect()
        };
        let stun = options
            .ice_servers
            .iter()
            .flat_map(|s| &s.urls)
            .find(|u| u.starts_with("stun:"));

        let (queue, packets) = mpsc::channel(1024);
        let mut all = Self {
            sockets: HashMap::new(),
            readers: Vec::new(),
            packets,
        };
        let mut candidates = Vec::new();
        for ip in addresses {
            // An address can vanish at any time, for example with a VPN.
            let Ok(socket) = UdpSocket::bind((ip, 0)).await else {
                continue;
            };
            let local = socket.local_addr()?;
            candidates.push(Candidate::host(local, "udp")?);
            if let (Some(url), true, false) = (stun, ip.is_ipv4(), options.loopback)
                && let Some(public) = stun::public_address(&socket, url).await
                && public != local
            {
                candidates.push(Candidate::server_reflexive(public, local, "udp")?);
            }
            let socket = Arc::new(socket);
            all.sockets.insert(local, socket.clone());
            let queue = queue.clone();
            let reader = tokio::spawn(async move {
                let mut buf = vec![0; 2000];
                loop {
                    match socket.recv_from(&mut buf).await {
                        Ok((n, from)) => {
                            let packet = Packet {
                                to: local,
                                from,
                                data: buf[..n].to_vec(),
                            };
                            if queue.send(packet).await.is_err() {
                                return;
                            }
                        }
                        // Windows and Linux report an unreachable peer here.
                        Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                    }
                }
            });
            all.readers.push(reader.abort_handle());
        }
        if candidates.is_empty() {
            return Err("no network".into());
        }
        Ok((all, candidates))
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        for reader in &self.readers {
            reader.abort();
        }
    }
}

struct Running {
    options: Options,
    rtc: Rtc,
    sockets: Sockets,
    channels: HashMap<ChannelId, String>,
    greeted: bool,
    connected: bool,
    started: Instant,
    last_ping: Instant,
    released: bool,
    video: Option<Mid>,
    display: Option<u32>,
    shown_at: Instant,
    requests: Arc<Semaphore>,
    pipeline: Option<Pipeline>,
    frames: mpsc::Receiver<Encoded>,
    input: Option<Input>,
    /// Messages for the control channel made by other threads.
    outbox: mpsc::Sender<FromHost>,
    outgoing: mpsc::Receiver<FromHost>,
    clipboard: Option<ClipboardSync>,
}

impl Running {
    fn new(s: Session) -> Self {
        let (outbox, outgoing) = mpsc::channel(32);
        let now = Instant::now();
        Self {
            options: s.options,
            rtc: s.rtc,
            sockets: s.sockets,
            channels: HashMap::new(),
            greeted: false,
            connected: false,
            started: now,
            last_ping: now,
            released: true,
            video: None,
            display: None,
            shown_at: now,
            requests: Arc::new(Semaphore::new(MAX_REQUESTS)),
            pipeline: None,
            frames: mpsc::channel(1).1,
            input: None,
            outbox,
            outgoing,
            clipboard: None,
        }
    }

    async fn run(&mut self, mut candidates: mpsc::Receiver<String>) -> Result<EndReason, AnyError> {
        let mut watching_permissions = self.options.permissions.clone();
        let mut tick = interval(Duration::from_millis(500));
        loop {
            // str0m must be drained after every change, before the next one.
            let deadline = loop {
                match self.rtc.poll_output()? {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        if let Some(socket) = self.sockets.sockets.get(&t.source) {
                            // A failed send is ordinary packet loss.
                            let _ = socket.try_send_to(&t.contents, t.destination);
                        }
                    }
                    Output::Event(e) => {
                        if let Some(reason) = self.event(e)? {
                            return Ok(reason);
                        }
                    }
                }
            };
            if deadline <= Instant::now() {
                self.rtc.handle_input(RtcInput::Timeout(Instant::now()))?;
                continue;
            }
            let watching = self.pipeline.is_some();
            tokio::select! {
                changed = watching_permissions.changed() => {
                    if changed.is_err() {
                        return Ok(EndReason::Closed);
                    }
                    if self.greeted {
                        self.greet()?;
                    }
                }
                Some(c) = candidates.recv() => {
                    // Browsers send local names we cannot resolve; those are skipped.
                    if let Ok(c) = Candidate::from_sdp_string(&c) {
                        self.rtc.add_remote_candidate(c);
                    }
                }
                Some(p) = self.sockets.packets.recv() => {
                    if let Ok(contents) = p.data.as_slice().try_into() {
                        let (source, destination) = (p.from, p.to);
                        let proto = Protocol::Udp;
                        let receive = Receive { proto, source, destination, contents };
                        let input = RtcInput::Receive(Instant::now(), receive);
                        if self.rtc.accepts(&input) {
                            self.rtc.handle_input(input)?;
                        }
                    }
                }
                frame = self.frames.recv(), if watching => match frame {
                    Some(f) => self.send_frame(&f)?,
                    None => return Ok(EndReason::CaptureUnavailable),
                },
                Some(m) = self.outgoing.recv() => self.send(channel::CONTROL, &m)?,
                Some(text) = next_clipboard(&mut self.clipboard) => {
                    self.send(channel::CLIPBOARD, &Clipboard { text })?;
                }
                _ = tick.tick() => {
                    if let Some(reason) = self.check_time() {
                        return Ok(reason);
                    }
                }
                () = sleep_until(deadline.into()) => {
                    self.rtc.handle_input(RtcInput::Timeout(Instant::now()))?;
                }
            }
        }
    }

    /// Tells the controller why, and gives the message a moment to leave.
    async fn say_goodbye(&mut self, reason: EndReason) {
        self.pipeline = None;
        self.input = None;
        if !self.connected
            || self
                .send(channel::CONTROL, &FromHost::Goodbye { reason })
                .is_err()
        {
            return;
        }
        let end = Instant::now() + Duration::from_millis(150);
        while Instant::now() < end {
            match self.rtc.poll_output() {
                Ok(Output::Transmit(t)) => {
                    if let Some(socket) = self.sockets.sockets.get(&t.source) {
                        let _ = socket.try_send_to(&t.contents, t.destination);
                    }
                }
                Ok(Output::Event(_)) => {}
                Ok(Output::Timeout(t)) => {
                    sleep_until(t.min(end).into()).await;
                    if self
                        .rtc
                        .handle_input(RtcInput::Timeout(Instant::now()))
                        .is_err()
                    {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    }

    fn check_time(&mut self) -> Option<EndReason> {
        if !self.connected {
            return (self.started.elapsed() > CONNECT_TIMEOUT).then_some(EndReason::Failed);
        }
        let silent = self.last_ping.elapsed();
        if silent > PING_RELEASE
            && !self.released
            && let Some(input) = &self.input
        {
            input.event(InputEvent::ReleaseAll);
            self.released = true;
        }
        // "Failed" tells the controller to try again.
        (silent > PING_TIMEOUT).then_some(EndReason::Failed)
    }

    fn event(&mut self, event: Event) -> Result<Option<EndReason>, AnyError> {
        match event {
            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                return Ok(Some(EndReason::Failed));
            }
            Event::Connected => {
                self.connected = true;
                self.last_ping = Instant::now();
                self.rtc
                    .bwe()
                    .set_bitrate(Bitrate::kbps(300), Bitrate::bps(MAX_BITRATE.into()));
            }
            Event::MediaAdded(m)
                if m.kind == MediaKind::Video && m.direction != Direction::RecvOnly =>
            {
                self.video = Some(m.mid);
            }
            Event::KeyframeRequest(_) => {
                if let Some(p) = &self.pipeline {
                    p.request_keyframe();
                }
            }
            Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => {
                if let Some(p) = &self.pipeline {
                    // Leaves room for resent packets and headers.
                    p.set_bitrate((estimate.as_u64() / 100 * 85).min(u32::MAX.into()) as u32);
                }
            }
            Event::ChannelOpen(id, label) => {
                self.channels.insert(id, label);
            }
            Event::ChannelClose(id) => {
                if self.channels.remove(&id).as_deref() == Some(channel::CONTROL) {
                    return Ok(Some(EndReason::Closed));
                }
            }
            Event::ChannelData(data) => return self.message(&data),
            _ => {}
        }
        Ok(None)
    }

    /// Every message is untrusted. Unknown or malformed ones are ignored, so newer
    /// controllers keep working.
    fn message(&mut self, data: &ChannelData) -> Result<Option<EndReason>, AnyError> {
        if data.data.len() > MAX_MESSAGE {
            return Ok(None);
        }
        let label = self.channels.get(&data.id).map_or("", String::as_str);
        if label == channel::CONTROL {
            return match serde_json::from_slice(&data.data) {
                Ok(m) => self.control(m),
                Err(_) => Ok(None),
            };
        }
        // Nothing else is accepted before the greeting.
        if !self.greeted {
            return Ok(None);
        }
        let allowed = self.allowed();
        match label {
            channel::INPUT if allowed.control => {
                if let (Some(i), Ok(e)) = (&self.input, serde_json::from_slice(&data.data)) {
                    i.event(e);
                    self.released = false;
                }
            }
            channel::POINTER if allowed.control => {
                if let (Some(i), Ok(m)) = (
                    &self.input,
                    serde_json::from_slice::<PointerMove>(&data.data),
                ) {
                    i.pointer(m);
                }
            }
            channel::CLIPBOARD if allowed.clipboard => {
                if let (Some(c), Ok(m)) = (
                    &self.clipboard,
                    serde_json::from_slice::<Clipboard>(&data.data),
                ) && m.text.len() <= MAX_CLIPBOARD
                {
                    c.set(m.text);
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn control(&mut self, message: ToHost) -> Result<Option<EndReason>, AnyError> {
        match message {
            ToHost::Hello {
                min_version,
                max_version,
            } => {
                if !(min_version..=max_version).contains(&PROTOCOL_VERSION) {
                    return Ok(Some(EndReason::UpdateRequired));
                }
                if !self.greeted {
                    self.greeted = true;
                    self.greet()?;
                }
            }
            ToHost::Ping { time } => {
                self.last_ping = Instant::now();
                self.send(channel::CONTROL, &FromHost::Pong { time })?;
            }
            _ if !self.greeted => {}
            ToHost::SelectDisplay { display } => self.show(display)?,
            ToHost::Request { id, action } => self.request(id, action)?,
        }
        Ok(None)
    }

    fn greet(&mut self) -> Result<(), AnyError> {
        let permissions = self.allowed();
        let all = if permissions.view {
            displays(self.options.source)
        } else {
            Vec::new()
        };
        let first = all.iter().find(|(d, _)| d.primary).or(all.first());
        self.display = first.map(|(d, _)| d.id);
        self.start_features();
        let hello = FromHost::Hello {
            version: PROTOCOL_VERSION,
            name: self.options.host_name.clone(),
            os: std::env::consts::OS.into(),
            permissions,
            displays: all.into_iter().map(|(d, _)| d).collect(),
            display: self.display,
        };
        self.send(channel::CONTROL, &hello)
    }

    /// Starts and stops features to match the current permissions.
    fn start_features(&mut self) {
        let allowed = self.allowed();
        let real = self.options.source == Source::Screen;

        if !allowed.view || self.video.is_none() {
            self.pipeline = None;
        } else if self.pipeline.is_none()
            && let Some(display) = self.display
        {
            // One frame of buffer: waiting frames would only add delay.
            let (tx, rx) = mpsc::channel(1);
            self.frames = rx;
            self.pipeline = Some(Pipeline::start(self.options.source, display, tx));
        }

        if !allowed.control {
            self.input = None;
        } else if self.input.is_none()
            && let Some(area) = self.area()
        {
            let outbox = self.outbox.clone();
            self.input = Some(if real {
                Input::start(area, move |reason| {
                    let _ = outbox.blocking_send(FromHost::InputBlocked { reason });
                })
            } else {
                Input::log_only(area)
            });
        }

        if !allowed.clipboard || !real {
            self.clipboard = None;
        } else if self.clipboard.is_none() {
            self.clipboard = Some(ClipboardSync::start());
        }
    }

    fn area(&self) -> Option<crate::input::Area> {
        displays(self.options.source)
            .into_iter()
            .find(|(d, _)| Some(d.id) == self.display)
            .map(|(_, area)| area)
    }

    fn show(&mut self, display: u32) -> Result<(), AnyError> {
        if !self.allowed().view
            || !displays(self.options.source)
                .iter()
                .any(|(d, _)| d.id == display)
        {
            return Ok(());
        }
        if self.display == Some(display) || self.shown_at.elapsed() < DISPLAY_PAUSE {
            return Ok(());
        }
        self.shown_at = Instant::now();
        self.display = Some(display);
        self.pipeline = None;
        self.start_features();
        if let (Some(input), Some(area)) = (&self.input, self.area()) {
            input.event(InputEvent::ReleaseAll);
            input.set_area(area);
        }
        self.send(channel::CONTROL, &FromHost::DisplaySelected { display })
    }

    fn allowed(&self) -> Permissions {
        *self.options.permissions.borrow()
    }

    fn request(&mut self, id: u32, action: Action) -> Result<(), AnyError> {
        if !action.permitted(&self.allowed()) {
            let result = Reply::NotAllowed;
            return self.send(channel::CONTROL, &FromHost::Response { id, result });
        }
        let harmless = matches!(action, Action::Stats | Action::Processes);
        if !harmless && self.options.source == Source::Test {
            let message = "disabled in test mode".into();
            let result = Reply::Failed { message };
            return self.send(channel::CONTROL, &FromHost::Response { id, result });
        }
        let Ok(slot) = self.requests.clone().try_acquire_owned() else {
            let message = "too many requests at once".into();
            let result = Reply::Failed { message };
            return self.send(channel::CONTROL, &FromHost::Response { id, result });
        };
        let outbox = self.outbox.clone();
        let permissions = self.options.permissions.clone();
        let audit = self.options.audit.clone();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            // The device may have been removed while this waited.
            let current = *permissions.borrow();
            let ended = permissions.has_changed().is_err();
            let result = if ended || !action.permitted(&current) {
                Reply::NotAllowed
            } else {
                if !harmless {
                    audit("action", &format!("{action:?}"));
                }
                manage::perform(&action)
            };
            let _ = outbox.blocking_send(FromHost::Response { id, result });
        });
        Ok(())
    }

    fn send(&mut self, label: &str, message: &impl Serialize) -> Result<(), AnyError> {
        let id = self
            .channels
            .iter()
            .find(|(_, l)| *l == label)
            .map(|(id, _)| *id);
        if let Some(mut channel) = id.and_then(|id| self.rtc.channel(id)) {
            channel.write(false, &serde_json::to_vec(message)?)?;
        }
        Ok(())
    }

    fn send_frame(&mut self, frame: &Encoded) -> Result<(), AnyError> {
        let Some(writer) = self.video.and_then(|mid| self.rtc.writer(mid)) else {
            return Ok(());
        };
        // Mode 1 allows frames larger than one packet.
        let pt = writer
            .payload_params()
            .find(|p| {
                p.spec().codec == Codec::H264 && p.spec().format.packetization_mode == Some(1)
            })
            .map(|p| p.pt())
            .ok_or("the controller cannot receive H.264")?;
        let captured = frame.captured.saturating_duration_since(self.started);
        let time = MediaTime::new(captured.as_micros() as u64 * 9 / 100, Frequency::NINETY_KHZ);
        let zero = MediaTime::new(0, Frequency::NINETY_KHZ);
        writer
            .playout_delay(zero, zero)
            .write(pt, Instant::now(), time, frame.data.as_slice())?;
        Ok(())
    }
}

/// Watches the clipboard on its own thread, because the systems only allow polling.
struct ClipboardSync {
    set: std::sync::mpsc::SyncSender<String>,
    changed: mpsc::Receiver<String>,
}

impl ClipboardSync {
    fn start() -> Self {
        let (set, incoming) = std::sync::mpsc::sync_channel::<String>(4);
        let (outgoing, changed) = mpsc::channel(4);
        std::thread::spawn(move || {
            let mut clipboard = match arboard::Clipboard::new() {
                Ok(c) => c,
                Err(e) => return tracing::warn!("no clipboard: {e}"),
            };
            // What was copied before the session is not sent.
            let mut last = clipboard.get_text().unwrap_or_default();
            loop {
                match incoming.recv_timeout(Duration::from_millis(500)) {
                    Ok(text) => {
                        if clipboard.set_text(&text).is_ok() {
                            last = text;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        let Ok(text) = clipboard.get_text() else {
                            continue;
                        };
                        if text != last {
                            last.clone_from(&text);
                            if text.len() <= MAX_CLIPBOARD && outgoing.blocking_send(text).is_err()
                            {
                                return;
                            }
                        }
                    }
                }
            }
        });
        Self { set, changed }
    }

    fn set(&self, text: String) {
        let _ = self.set.try_send(text);
    }
}

async fn next_clipboard(clipboard: &mut Option<ClipboardSync>) -> Option<String> {
    match clipboard {
        Some(c) => c.changed.recv().await,
        None => None,
    }
}
