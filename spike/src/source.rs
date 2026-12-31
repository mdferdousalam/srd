//! Frame sources. Both keep only the newest frame: a late frame is worthless.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use apple_cf::iosurface::IOSurface;
use screencapturekit::cm::SCFrameStatus;
use screencapturekit::prelude::*;

use crate::Options;
use crate::clock::{mach_ticks_to_us, now_us};

pub struct Frame {
    pub surface: IOSurface,
    /// When the frame was shown on (or, for the test source, drawn for) the host.
    pub shown_us: u64,
}

// SAFETY: IOSurface is a reference-counted kernel object designed to be shared
// between threads and processes. We only read it after handing it over.
unsafe impl Send for Frame {}

#[derive(Default)]
pub struct Slot {
    frame: Mutex<Option<Frame>>,
    ready: Condvar,
    pub replaced: AtomicU64,
}

impl Slot {
    fn put(&self, frame: Frame) {
        if self.frame.lock().unwrap().replace(frame).is_some() {
            self.replaced.fetch_add(1, Ordering::Relaxed);
        }
        self.ready.notify_one();
    }

    pub fn take(&self, timeout: Duration) -> Option<Frame> {
        let guard = self.frame.lock().unwrap();
        let (mut guard, _) = self
            .ready
            .wait_timeout_while(guard, timeout, |f| f.is_none())
            .unwrap();
        guard.take()
    }
}

/// Stops capturing when dropped.
pub enum Source {
    Screen(SCStream),
    Test(Arc<AtomicBool>),
}

impl Drop for Source {
    fn drop(&mut self) {
        match self {
            Source::Screen(stream) => {
                let _ = stream.stop_capture();
            }
            Source::Test(stop) => stop.store(true, Ordering::Relaxed),
        }
    }
}

pub fn start(opts: &Options, slot: Arc<Slot>) -> Result<Source, String> {
    if opts.test_source {
        Ok(start_test(opts, slot))
    } else {
        start_screen(opts, slot).map_err(|e| {
            format!(
                "screen capture failed: {e}\n  Allow this terminal under System Settings > \
                 Privacy & Security > Screen & System Audio Recording, then restart it.\n  \
                 Or run with --source test."
            )
        })
    }
}

fn start_screen(opts: &Options, slot: Arc<Slot>) -> Result<Source, Box<dyn std::error::Error>> {
    let display = SCShareableContent::get()?
        .displays()
        .into_iter()
        .next()
        .ok_or("no display found")?;
    let filter = SCContentFilter::create()
        .with_display(&display)
        .with_excluding_windows(&[])
        .build()?;
    let config = SCStreamConfiguration::new()
        .with_width(opts.width)
        .with_height(opts.height)
        .with_pixel_format(PixelFormat::YCbCr_420v)
        .with_shows_cursor(true)
        .with_queue_depth(4)
        .with_fps(opts.fps);
    let mut stream = SCStream::new(&filter, &config)?;
    stream.add_output_handler(
        move |sample: CMSampleBuffer, kind: SCStreamOutputType| {
            if !matches!(kind, SCStreamOutputType::Screen)
                || !matches!(sample.frame_status(), Some(SCFrameStatus::Complete))
            {
                return;
            }
            let Some(surface) = sample.pixel_buffer().and_then(|b| b.io_surface()) else {
                return;
            };
            let shown_us = sample.display_time().map_or_else(now_us, mach_ticks_to_us);
            slot.put(Frame { surface, shown_us });
        },
        SCStreamOutputType::Screen,
    )?;
    stream.start_capture()?;
    Ok(Source::Screen(stream))
}

/// A scrolling pattern: every pixel changes in every frame, which is harder on
/// the encoder than normal desktop use.
fn start_test(opts: &Options, slot: Arc<Slot>) -> Source {
    const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let (w, h, fps) = (opts.width as usize, opts.height as usize, opts.fps);
    thread::spawn(move || {
        let row: Vec<u8> = (0..w * 2)
            .flat_map(|x| {
                let on = (x / 40) % 2 == 0;
                [
                    (x % 256) as u8,
                    if on { 200 } else { 40 },
                    (x / 7 % 256) as u8,
                    255,
                ]
            })
            .collect();
        let surfaces: Vec<IOSurface> = (0..6)
            .map(|_| IOSurface::create(w, h, BGRA, 4).expect("IOSurface"))
            .collect();
        let period = 1_000_000 / u64::from(fps);
        let mut next = now_us();
        for n in 0usize.. {
            if stopped.load(Ordering::Relaxed) {
                return;
            }
            let surface = &surfaces[n % surfaces.len()];
            {
                let mut guard = surface.lock_read_write().expect("lock");
                let stride = guard.bytes_per_row();
                // SAFETY: six surfaces rotate, so this one is no longer being encoded.
                let bytes = unsafe { guard.as_slice_mut() }.expect("writable");
                for y in 0..h {
                    let shift = ((n * 8 + y / 60 * 20) % w) * 4;
                    bytes[y * stride..y * stride + w * 4]
                        .copy_from_slice(&row[shift..shift + w * 4]);
                }
            }
            slot.put(Frame {
                surface: surface.clone(),
                shown_us: now_us(),
            });
            next += period;
            thread::sleep(Duration::from_micros(next.saturating_sub(now_us())));
        }
    });
    Source::Test(stop)
}
