use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use apple_cf::cm::CMTime;
use videotoolbox::compression::{CompressionSession, FrameProperties, HardwareAcceleration};
use videotoolbox::{Codec, ProfileLevel};

use crate::Options;
use crate::clock::now_us;
use crate::h264::to_annex_b;
use crate::source::{Frame, Slot};

pub struct Encoded {
    pub data: Vec<u8>,
    pub shown_us: u64,
    pub picked_us: u64,
    pub encoded_us: u64,
}

pub struct Control {
    pub keyframe: AtomicBool,
    pub bitrate: AtomicI32,
    pub stop: AtomicBool,
}

pub fn spawn(
    opts: &Options,
    slot: Arc<Slot>,
    control: Arc<Control>,
    out: Sender<Encoded>,
    wake: impl Fn() + Send + 'static,
) -> JoinHandle<()> {
    let (w, h, fps) = (opts.width as i32, opts.height as i32, opts.fps);
    thread::spawn(move || {
        if let Err(e) = run(w, h, fps, &slot, &control, &out, &wake) {
            eprintln!("encoder stopped: {e}");
        }
    })
}

fn run(
    w: i32,
    h: i32,
    fps: u32,
    slot: &Slot,
    control: &Control,
    out: &Sender<Encoded>,
    wake: &impl Fn(),
) -> Result<(), Box<dyn std::error::Error>> {
    let mut bitrate = control.bitrate.load(Ordering::Relaxed);
    let session = CompressionSession::builder(w, h, Codec::H264)
        .with_hardware_acceleration(HardwareAcceleration::Required)
        .with_low_latency_rate_control(true)
        .with_real_time(true)
        .with_allow_frame_reordering(false)
        .with_expected_frame_rate(f64::from(fps))
        .with_max_keyframe_interval(i32::MAX)
        .with_profile_level(ProfileLevel::H264ConstrainedHighAutoLevel)
        .with_average_bit_rate(bitrate)
        .build()?;

    let mut last: Option<Frame> = None;
    while !control.stop.load(Ordering::Relaxed) {
        let wanted = control.bitrate.load(Ordering::Relaxed);
        if wanted.abs_diff(bitrate) > bitrate.unsigned_abs() / 20 {
            crate::set_bitrate(&session, wanted)?;
            bitrate = wanted;
        }

        match slot.take(Duration::from_millis(50)) {
            Some(frame) => last = Some(frame),
            // The screen is still. Resend it only if the viewer needs a keyframe.
            None if control.keyframe.load(Ordering::Relaxed) => {
                if let Some(frame) = &mut last {
                    frame.shown_us = now_us();
                }
            }
            None => continue,
        }
        let Some(frame) = &last else { continue };

        let force = control.keyframe.swap(false, Ordering::Relaxed);
        let picked_us = now_us();
        let encoded = session.encode_with_properties(
            &frame.surface,
            CMTime::new(picked_us as i64, 1_000_000),
            FrameProperties::new().with_force_key_frame(force),
        )?;
        let Some(sample) = encoded.cm_sample_buffer() else {
            // Dropped by rate control. Do not lose a keyframe request with it.
            control.keyframe.fetch_or(force, Ordering::Relaxed);
            continue;
        };
        let sets = if sample.is_sync_sample() {
            crate::parameter_sets(sample)?
        } else {
            Vec::new()
        };
        let data = to_annex_b(&encoded.data, &sets).ok_or("malformed encoder output")?;
        let sent = out.send(Encoded {
            data,
            shown_us: frame.shown_us,
            picked_us,
            encoded_us: now_us(),
        });
        if sent.is_err() {
            break;
        }
        wake();
    }
    Ok(())
}
