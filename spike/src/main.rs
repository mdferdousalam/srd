//! Phase 0 spike: capture -> VideoToolbox -> str0m -> browser, with latency
//! measured per frame. Throwaway code; see README.md for its limits.

#[cfg(not(target_os = "macos"))]
compile_error!("the Phase 0 spike only runs on macOS");

mod clock;
mod encoder;
mod h264;
mod session;
mod source;

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use apple_cf::cf::CFNumber;
use apple_cf::cm::CMSampleBuffer;
use tiny_http::{Header, Method, Request, Response, Server};
use videotoolbox::VTError;
use videotoolbox::compression::CompressionSession;

const PAGE: &str = include_str!("viewer.html");
const MAX_BODY: u64 = 64 * 1024;
const USAGE: &str = "usage: srd-spike [--source screen|test] [--lan] [--port N] [--fps N]
                 [--size WxH] [--max-mbps N] [--turn URL,USER,PASSWORD]

--lan   let other devices on this network connect (default: this Mac only)
--turn  force all traffic through a TURN relay, to test relaying";

pub struct Options {
    pub test_source: bool,
    pub lan: bool,
    pub port: u16,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    pub max_bitrate: i32,
    pub turn: Option<[String; 3]>,
}

fn parse_args() -> Result<Options, String> {
    let mut o = Options {
        test_source: false,
        lan: false,
        port: 8787,
        fps: 60,
        width: 1920,
        height: 1080,
        max_bitrate: 15_000_000,
        turn: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--lan" {
            o.lan = true;
            continue;
        }
        let value = args
            .next()
            .ok_or(format!("{arg}: unknown or missing value"))?;
        let bad = || format!("{arg}: invalid value {value}");
        match arg.as_str() {
            "--source" => {
                o.test_source = match value.as_str() {
                    "test" => true,
                    "screen" => false,
                    _ => return Err(bad()),
                }
            }
            "--port" => o.port = value.parse().map_err(|_| bad())?,
            "--fps" => {
                o.fps = value
                    .parse()
                    .ok()
                    .filter(|f| (1..=120).contains(f))
                    .ok_or_else(bad)?
            }
            "--size" => {
                let (w, h) = value.split_once('x').ok_or_else(bad)?;
                let dim = |s: &str| {
                    s.parse::<u32>()
                        .ok()
                        .filter(|d| (64..=4096).contains(d) && d % 2 == 0)
                };
                o.width = dim(w).ok_or_else(bad)?;
                o.height = dim(h).ok_or_else(bad)?;
            }
            "--max-mbps" => {
                let mbps: i32 = value
                    .parse()
                    .ok()
                    .filter(|m| (1..=100).contains(m))
                    .ok_or_else(bad)?;
                o.max_bitrate = mbps * 1_000_000;
            }
            "--turn" => {
                let parts: Vec<String> = value.splitn(3, ',').map(str::to_owned).collect();
                o.turn = Some(parts.try_into().map_err(|_| bad())?);
            }
            _ => return Err(format!("unknown option {arg}")),
        }
    }
    Ok(o)
}

/// The address used to reach other machines. Connecting a UDP socket sends nothing.
fn local_ip() -> Result<IpAddr, String> {
    let find = || {
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        s.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
        s.local_addr()
    };
    find()
        .map(|a| a.ip())
        .map_err(|e: std::io::Error| format!("no network: {e}"))
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    if let Err(e) = serve() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn serve() -> Result<(), String> {
    let opts = Arc::new(parse_args().map_err(|e| format!("{e}\n\n{USAGE}"))?);
    // Loopback keeps local runs private and avoids macOS firewall prompts. A relay
    // cannot forward to loopback, so relay tests use the network address.
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let host = if opts.lan { local_ip()? } else { loopback };
    let ip = if opts.turn.is_some() {
        local_ip()?
    } else {
        host
    };
    str0m::crypto::from_feature_flags().install_process_default();

    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(|e| e.to_string())?;
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();

    let server = Server::http((host, opts.port)).map_err(|e| format!("cannot listen: {e}"))?;
    println!("open http://{host}:{}/?t={token}", opts.port);
    if opts.lan {
        println!("anyone with this link can see the screen; stop with Ctrl-C");
    }

    let mut active = Arc::new(AtomicBool::new(false));
    for request in server.incoming_requests() {
        handle(request, &opts, &token, ip, &mut active);
    }
    Ok(())
}

fn handle(
    mut request: Request,
    opts: &Arc<Options>,
    token: &str,
    ip: IpAddr,
    active: &mut Arc<AtomicBool>,
) {
    let url = request.url().to_owned();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    if query.strip_prefix("t=") != Some(token) {
        let _ = request.respond(Response::empty(403));
        return;
    }
    let mut body = Vec::new();
    if request
        .as_reader()
        .take(MAX_BODY)
        .read_to_end(&mut body)
        .is_err()
    {
        return;
    }

    let (kind, reply) = match (request.method(), path) {
        (Method::Get, "/") => ("text/html; charset=utf-8", PAGE.to_owned()),
        (Method::Get, "/config") => ("application/json", serde_json::json!(opts.turn).to_string()),
        (Method::Post, "/offer") => {
            let answer = serde_json::from_slice(&body)
                .map_err(Into::into)
                .and_then(|offer| {
                    active.store(true, Ordering::Relaxed); // One viewer at a time.
                    *active = Arc::new(AtomicBool::new(false));
                    session::start(opts.clone(), offer, ip, active.clone())
                });
            match answer {
                Ok(a) => (
                    "application/json",
                    serde_json::to_string(&a).expect("answer"),
                ),
                Err(e) => {
                    eprintln!("offer refused: {e}");
                    let _ = request.respond(Response::empty(400));
                    return;
                }
            }
        }
        (Method::Post, "/stats") => {
            // Reparse so that only valid JSON reaches the terminal.
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body) {
                println!("stats {v}");
            }
            ("text/plain", String::new())
        }
        _ => {
            let _ = request.respond(Response::empty(404));
            return;
        }
    };
    let header = |k: &str, v: &str| Header::from_bytes(k, v).expect("static header");
    let _ = request.respond(
        Response::from_string(reply)
            .with_header(header("Content-Type", kind))
            .with_header(header("Cache-Control", "no-store"))
            .with_header(header("Referrer-Policy", "no-referrer")),
    );
}

pub fn set_bitrate(session: &CompressionSession, bps: i32) -> Result<(), VTError> {
    let value = CFNumber::from_i64(i64::from(bps));
    // SAFETY: the key is a VideoToolbox constant and expects a CFNumber.
    unsafe {
        session.set_property(
            videotoolbox::ffi::kVTCompressionPropertyKey_AverageBitRate,
            value.as_ptr().cast_const(),
        )
    }
}

/// SPS and PPS, needed in front of every keyframe.
pub fn parameter_sets(sample: &CMSampleBuffer) -> Result<Vec<Vec<u8>>, String> {
    let format = sample.format_description().ok_or("no format description")?;
    let sets = format
        .video_parameter_sets()
        .map_err(|e| format!("parameter sets: {e}"))?;
    if sets.nal_unit_header_length != 4 {
        return Err("unexpected NAL length size".into());
    }
    Ok(sets.parameter_sets)
}
