//! Capture and encoding. Runs only while a controller is watching.

#[cfg(target_os = "macos")]
mod macos;
mod portable;
mod test_pattern;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use srd_proto::peer::Display;
use tokio::sync::mpsc::Sender;

use crate::input::Area;

pub const START_BITRATE: u32 = 6_000_000;
pub const MIN_BITRATE: u32 = 400_000;
pub const MAX_BITRATE: u32 = 20_000_000;
const FPS: u32 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Screen,
    /// A moving pattern. Input, clipboard and power are disabled with it.
    Test,
}

pub struct Encoded {
    /// H.264 in Annex B format.
    pub data: Vec<u8>,
    pub captured: Instant,
}

enum Image {
    Rgba {
        width: u32,
        height: u32,
        data: Vec<u8>,
    },
    #[cfg(target_os = "macos")]
    Surface(apple_cf::iosurface::IOSurface),
}

struct Frame {
    image: Image,
    captured: Instant,
}

trait Capture {
    /// `Ok(None)` means nothing changed within `timeout`.
    fn next(&mut self, timeout: Duration) -> Result<Option<Frame>, String>;
}

trait Encoder {
    /// `Ok(None)` means the encoder dropped the frame to keep the bitrate.
    fn encode(&mut self, frame: &Frame, keyframe: bool) -> Result<Option<Vec<u8>>, String>;
    fn set_bitrate(&mut self, bps: u32) -> Result<(), String>;
}

/// Capture and the encoder that fits it.
type Parts = (Box<dyn Capture>, Box<dyn Encoder>);

struct Control {
    keyframe: AtomicBool,
    bitrate: AtomicU32,
    stop: AtomicBool,
}

/// A running pipeline. It stops when dropped, and closes its channel if it fails.
pub struct Pipeline(Arc<Control>);

impl Pipeline {
    pub fn start(source: Source, display: u32, out: Sender<Encoded>) -> Self {
        let control = Arc::new(Control {
            keyframe: AtomicBool::new(true),
            bitrate: AtomicU32::new(START_BITRATE),
            stop: AtomicBool::new(false),
        });
        let shared = control.clone();
        thread::spawn(move || {
            if let Err(e) = run(source, display, &shared, &out) {
                tracing::error!("video stopped: {e}");
            }
        });
        Self(control)
    }

    pub fn request_keyframe(&self) {
        self.0.keyframe.store(true, Ordering::Relaxed);
    }

    pub fn set_bitrate(&self, bps: u32) {
        let bps = bps.clamp(MIN_BITRATE, MAX_BITRATE);
        self.0.bitrate.store(bps, Ordering::Relaxed);
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

fn open(source: Source, display: u32) -> Result<Parts, String> {
    match source {
        Source::Test => Ok((
            Box::new(test_pattern::Pattern::new()),
            Box::new(portable::OpenH264::new(START_BITRATE)?),
        )),
        #[cfg(target_os = "macos")]
        Source::Screen => macos::open(display),
        #[cfg(not(target_os = "macos"))]
        Source::Screen => portable::open(display),
    }
}

fn run(
    source: Source,
    display: u32,
    control: &Control,
    out: &Sender<Encoded>,
) -> Result<(), String> {
    let (mut capture, mut encoder) = open(source, display)?;
    let mut bitrate = START_BITRATE;
    let mut last: Option<Frame> = None;
    while !control.stop.load(Ordering::Relaxed) {
        let wanted = control.bitrate.load(Ordering::Relaxed);
        if wanted.abs_diff(bitrate) > bitrate / 10 {
            encoder.set_bitrate(wanted)?;
            bitrate = wanted;
        }
        match capture.next(Duration::from_millis(50))? {
            Some(frame) => last = Some(frame),
            // A still screen is sent again only when the viewer needs a keyframe.
            None if control.keyframe.load(Ordering::Relaxed) => {
                if let Some(frame) = &mut last {
                    frame.captured = Instant::now();
                }
            }
            None => continue,
        }
        let Some(frame) = &last else { continue };
        let keyframe = control.keyframe.swap(false, Ordering::Relaxed);
        let Some(data) = encoder.encode(frame, keyframe)? else {
            control.keyframe.fetch_or(keyframe, Ordering::Relaxed);
            continue;
        };
        let encoded = Encoded {
            data,
            captured: frame.captured,
        };
        if out.blocking_send(encoded).is_err() {
            break;
        }
    }
    Ok(())
}

/// Displays that can be shown, with their position for input.
pub fn displays(source: Source) -> Vec<(Display, Area)> {
    if source == Source::Test {
        let (width, height) = test_pattern::SIZE;
        let display = Display {
            id: 0,
            name: "Test pattern".into(),
            width,
            height,
            primary: true,
        };
        let area = Area {
            x: 0,
            y: 0,
            width,
            height,
        };
        return vec![(display, area)];
    }
    let monitors = xcap::Monitor::all().unwrap_or_else(|e| {
        tracing::error!("cannot list displays: {e}");
        Vec::new()
    });
    monitors
        .iter()
        .filter_map(|m| {
            let (width, height) = (m.width().ok()?, m.height().ok()?);
            let display = Display {
                id: m.id().ok()?,
                name: m.friendly_name().or_else(|_| m.name()).unwrap_or_default(),
                width,
                height,
                primary: m.is_primary().unwrap_or(false),
            };
            let area = Area {
                x: m.x().ok()?,
                y: m.y().ok()?,
                width,
                height,
            };
            Some((display, area))
        })
        .collect()
}

/// Largest even size within `max` that keeps the shape.
fn fit(width: u32, height: u32, max: (u32, u32)) -> (u32, u32) {
    let scale = (f64::from(max.0) / f64::from(width))
        .min(f64::from(max.1) / f64::from(height))
        .min(1.0);
    let even = |v: u32| ((f64::from(v) * scale).round() as u32 & !1).max(2);
    (even(width), even(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_sizes() {
        assert_eq!(fit(3456, 2234, (1920, 1200)), (1856, 1200));
        assert_eq!(fit(1280, 720, (1920, 1200)), (1280, 720));
        assert_eq!(fit(1367, 769, (1920, 1200)), (1366, 768));
    }
}
