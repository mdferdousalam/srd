//! One viewer session: str0m event loop on a single UDP socket.

use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use str0m::bwe::{Bitrate, BweKind};
use str0m::change::{SdpAnswer, SdpOffer};
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{Extension, ExtensionMap};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

use crate::Options;
use crate::clock::now_us;
use crate::encoder::{self, Control, Encoded};
use crate::source::{self, Slot, Source};

type AnyError = Box<dyn std::error::Error + Send + Sync>;

const START_BITRATE: i32 = 6_000_000;

pub fn start(
    opts: Arc<Options>,
    offer: SdpOffer,
    ip: IpAddr,
    cancel: Arc<AtomicBool>,
) -> Result<SdpAnswer, AnyError> {
    let mut exts = ExtensionMap::standard();
    exts.set(5, Extension::PlayoutDelay);
    let mut rtc = Rtc::builder()
        .clear_codecs()
        .enable_h264(true)
        .set_extension_map(exts)
        .enable_bwe(Some(Bitrate::bps(START_BITRATE as u64)))
        .build(Instant::now());

    let socket = UdpSocket::bind((ip, 0))?;
    let addr = socket.local_addr()?;
    rtc.add_local_candidate(Candidate::host(addr, "udp")?);
    let answer = rtc.sdp_api().accept_offer(offer)?;

    thread::spawn(move || match run(&opts, rtc, &socket, addr, &cancel) {
        Ok(()) => println!("session ended"),
        Err(e) => eprintln!("session failed: {e}"),
    });
    Ok(answer)
}

/// Capture and encoding exist only while a viewer is connected.
struct Pipeline {
    _source: Source,
    control: Arc<Control>,
    slot: Arc<Slot>,
    frames: Receiver<Encoded>,
}

impl Pipeline {
    fn start(opts: &Options, addr: SocketAddr) -> Result<(Self, SocketAddr), AnyError> {
        let slot = Arc::new(Slot::default());
        let control = Arc::new(Control {
            keyframe: AtomicBool::new(true),
            bitrate: AtomicI32::new(START_BITRATE),
            stop: AtomicBool::new(false),
        });
        let source = source::start(opts, slot.clone())?;
        // The loop blocks on its UDP socket, so a tiny datagram wakes it up.
        let waker = UdpSocket::bind((addr.ip(), 0))?;
        let waker_addr = waker.local_addr()?;
        let (tx, frames) = channel();
        encoder::spawn(opts, slot.clone(), control.clone(), tx, move || {
            let _ = waker.send_to(&[0], addr);
        });
        let pipeline = Self {
            _source: source,
            control,
            slot,
            frames,
        };
        Ok((pipeline, waker_addr))
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.control.stop.store(true, Ordering::Relaxed);
        println!(
            "capture stopped; {} frames skipped before encoding",
            self.slot.replaced.load(Ordering::Relaxed)
        );
    }
}

fn run(
    opts: &Options,
    mut rtc: Rtc,
    socket: &UdpSocket,
    addr: SocketAddr,
    cancel: &AtomicBool,
) -> Result<(), AnyError> {
    let mut video: Option<Mid> = None;
    let mut meta: Option<ChannelId> = None;
    let mut pipeline: Option<(Pipeline, SocketAddr)> = None;
    let mut buf = vec![0u8; 2000];
    let created = Instant::now();

    while !cancel.load(Ordering::Relaxed) {
        if pipeline.is_none() && created.elapsed() > Duration::from_secs(30) {
            return Err("viewer never connected".into());
        }

        let deadline = match rtc.poll_output()? {
            Output::Transmit(t) => {
                // A failed send is packet loss as far as WebRTC is concerned.
                let _ = socket.send_to(&t.contents, t.destination);
                continue;
            }
            Output::Event(event) => {
                match event {
                    Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                        return Ok(());
                    }
                    Event::MediaAdded(m)
                        if m.kind == MediaKind::Video && m.direction != Direction::RecvOnly =>
                    {
                        video = Some(m.mid);
                    }
                    Event::Connected => {
                        println!("viewer connected; starting capture");
                        pipeline = Some(Pipeline::start(opts, addr)?);
                        rtc.bwe()
                            .set_bitrate(Bitrate::kbps(300), Bitrate::bps(opts.max_bitrate as u64));
                    }
                    Event::KeyframeRequest(_) => {
                        if let Some((p, _)) = &pipeline {
                            p.control.keyframe.store(true, Ordering::Relaxed);
                        }
                    }
                    Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => {
                        if let Some((p, _)) = &pipeline {
                            // Leave headroom for retransmission and headers.
                            let target = (estimate.as_u64() as f64 * 0.85) as i64;
                            let target = target.clamp(500_000, i64::from(opts.max_bitrate));
                            p.control.bitrate.store(target as i32, Ordering::Relaxed);
                        }
                    }
                    Event::ChannelOpen(id, _) => meta = Some(id),
                    Event::ChannelData(d) => {
                        // Clock sync: echo the viewer's time with ours.
                        let msg: serde_json::Value = serde_json::from_slice(&d.data)?;
                        if let Some(ping) = msg.get("ping") {
                            let reply = json!({"pong": ping, "host_us": now_us()}).to_string();
                            if let Some(mut ch) = rtc.channel(d.id) {
                                ch.write(false, reply.as_bytes())?;
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            Output::Timeout(t) => t,
        };

        if let (Some((p, _)), Some(mid)) = (&pipeline, video)
            && let Ok(frame) = p.frames.try_recv()
        {
            send_frame(&mut rtc, mid, meta, &frame)?;
            continue;
        }

        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        if wait.is_zero() {
            rtc.handle_input(Input::Timeout(Instant::now()))?;
            continue;
        }
        socket.set_read_timeout(Some(wait.max(Duration::from_micros(100))))?;
        match socket.recv_from(&mut buf) {
            Ok((_, from)) if pipeline.as_ref().is_some_and(|(_, w)| *w == from) => {}
            Ok((n, source)) => {
                if let Ok(contents) = buf[..n].try_into() {
                    let receive = Receive {
                        proto: Protocol::Udp,
                        source,
                        destination: addr,
                        contents,
                    };
                    let input = Input::Receive(Instant::now(), receive);
                    if rtc.accepts(&input) {
                        rtc.handle_input(input)?;
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                rtc.handle_input(Input::Timeout(Instant::now()))?;
            }
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn send_frame(
    rtc: &mut Rtc,
    mid: Mid,
    meta: Option<ChannelId>,
    f: &Encoded,
) -> Result<(), AnyError> {
    let Some(writer) = rtc.writer(mid) else {
        return Ok(());
    };
    // Packetization mode 1 allows frames larger than one packet.
    let pt = writer
        .payload_params()
        .find(|p| p.spec().codec == Codec::H264 && p.spec().format.packetization_mode == Some(1))
        .map(|p| p.pt())
        .ok_or("viewer does not support H.264 packetization mode 1")?;
    let rtp = f.shown_us * 9 / 100;
    let zero = MediaTime::new(0, Frequency::NINETY_KHZ);
    writer.playout_delay(zero, zero).write(
        pt,
        Instant::now(),
        MediaTime::new(rtp, Frequency::NINETY_KHZ),
        f.data.as_slice(),
    )?;

    if let Some(mut ch) = meta.and_then(|id| rtc.channel(id)) {
        let info = json!({
            "rtp": rtp as u32,
            "shown": f.shown_us,
            "picked": f.picked_us,
            "encoded": f.encoded_us,
            "sent": now_us(),
            "bytes": f.data.len(),
        });
        ch.write(false, info.to_string().as_bytes())?;
    }
    Ok(())
}
