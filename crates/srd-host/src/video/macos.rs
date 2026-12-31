//! ScreenCaptureKit and VideoToolbox: frames stay on the GPU.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use apple_cf::cf::CFNumber;
use apple_cf::cm::CMTime;
use apple_cf::iosurface::IOSurface;
use screencapturekit::cm::SCFrameStatus;
use screencapturekit::prelude::*;
use videotoolbox::compression::{CompressionSession, FrameProperties, HardwareAcceleration};
use videotoolbox::{Codec, ProfileLevel};

use super::{Capture, Encoder, Frame, Image, Parts, START_BITRATE, fit};

const MAX_SIZE: (u32, u32) = (2560, 1600);

const FPS: u32 = 60;

pub fn open(display: u32) -> Result<Parts, String> {
    let screen = open_screen(display).map_err(|e| {
        format!(
            "{e}. Allow SRD under System Settings > Privacy & Security > \
             Screen & System Audio Recording, then restart it."
        )
    })?;
    let encoder = VideoToolbox::new(screen.size)?;
    Ok((Box::new(screen), Box::new(encoder)))
}

/// Holds only the newest frame: a late frame is worthless.
#[derive(Default)]
struct Slot {
    frame: Mutex<Option<(IOSurface, Instant)>>,
    ready: Condvar,
}

// SAFETY: IOSurface is a reference-counted kernel object made for sharing between
// threads and processes. We only read it.
unsafe impl Send for Slot {}
// SAFETY: as above; the mutex guards the handle itself.
unsafe impl Sync for Slot {}

struct Screen {
    stream: SCStream,
    slot: Arc<Slot>,
    size: (u32, u32),
}

fn open_screen(id: u32) -> Result<Screen, Box<dyn std::error::Error>> {
    let display = SCShareableContent::get()?
        .displays()
        .into_iter()
        .find(|d| d.display_id() == id)
        .ok_or("the display is gone")?;
    let filter = SCContentFilter::create()
        .with_display(&display)
        .with_excluding_windows(&[])
        .build()?;
    // Sizes are in points; Retina displays have twice the pixels.
    let size = fit(display.width() * 2, display.height() * 2, MAX_SIZE);
    let config = SCStreamConfiguration::new()
        .with_width(size.0)
        .with_height(size.1)
        .with_pixel_format(PixelFormat::YCbCr_420v)
        .with_shows_cursor(true)
        .with_queue_depth(4)
        .with_fps(FPS);
    let slot = Arc::new(Slot::default());
    let shared = slot.clone();
    let mut stream = SCStream::new(&filter, &config)?;
    stream.add_output_handler(
        move |sample: CMSampleBuffer, kind: SCStreamOutputType| {
            if matches!(kind, SCStreamOutputType::Screen)
                && matches!(sample.frame_status(), Some(SCFrameStatus::Complete))
                && let Some(surface) = sample.pixel_buffer().and_then(|b| b.io_surface())
            {
                *shared.frame.lock().unwrap() = Some((surface, Instant::now()));
                shared.ready.notify_one();
            }
        },
        SCStreamOutputType::Screen,
    )?;
    stream.start_capture()?;
    Ok(Screen { stream, slot, size })
}

impl Capture for Screen {
    fn next(&mut self, timeout: Duration) -> Result<Option<Frame>, String> {
        let guard = self.slot.frame.lock().unwrap();
        let (mut guard, _) = self
            .slot
            .ready
            .wait_timeout_while(guard, timeout, |f| f.is_none())
            .unwrap();
        Ok(guard.take().map(|(surface, captured)| Frame {
            image: Image::Surface(surface),
            captured,
        }))
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.stream.stop_capture();
    }
}

struct VideoToolbox {
    session: CompressionSession,
    epoch: Instant,
}

impl VideoToolbox {
    fn new((width, height): (u32, u32)) -> Result<Self, String> {
        let session = CompressionSession::builder(width as i32, height as i32, Codec::H264)
            .with_hardware_acceleration(HardwareAcceleration::Preferred)
            .with_low_latency_rate_control(true)
            .with_real_time(true)
            .with_allow_frame_reordering(false)
            .with_expected_frame_rate(f64::from(FPS))
            .with_max_keyframe_interval(i32::MAX)
            .with_profile_level(ProfileLevel::H264ConstrainedHighAutoLevel)
            .with_average_bit_rate(START_BITRATE as i32)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            session,
            epoch: Instant::now(),
        })
    }
}

impl Encoder for VideoToolbox {
    fn encode(&mut self, frame: &Frame, keyframe: bool) -> Result<Option<Vec<u8>>, String> {
        let Image::Surface(surface) = &frame.image else {
            return Err("unsupported image format".into());
        };
        let time = CMTime::new(self.epoch.elapsed().as_micros() as i64, 1_000_000);
        let options = FrameProperties::new().with_force_key_frame(keyframe);
        let encoded = self
            .session
            .encode_with_properties(surface, time, options)
            .map_err(|e| e.to_string())?;
        let Some(sample) = encoded.cm_sample_buffer() else {
            return Ok(None);
        };
        let mut sets = Vec::new();
        if sample.is_sync_sample() {
            let format = sample.format_description().ok_or("no format description")?;
            let found = format
                .video_parameter_sets()
                .map_err(|e| format!("no parameter sets ({e})"))?;
            if found.nal_unit_header_length != 4 {
                return Err("unexpected NAL length size".into());
            }
            sets = found.parameter_sets;
        }
        annex_b(&encoded.data, &sets)
            .map(Some)
            .ok_or_else(|| "malformed encoder output".into())
    }

    fn set_bitrate(&mut self, bps: u32) -> Result<(), String> {
        let value = CFNumber::from_i64(i64::from(bps));
        // SAFETY: the key is a VideoToolbox constant and expects a CFNumber.
        unsafe {
            self.session.set_property(
                videotoolbox::ffi::kVTCompressionPropertyKey_AverageBitRate,
                value.as_ptr().cast_const(),
            )
        }
        .map_err(|e| e.to_string())
    }
}

/// VideoToolbox puts a length before each NAL unit; WebRTC wants start codes.
fn annex_b(avcc: &[u8], parameter_sets: &[Vec<u8>]) -> Option<Vec<u8>> {
    const START: [u8; 4] = [0, 0, 0, 1];
    let mut out = Vec::with_capacity(avcc.len() + 128);
    for set in parameter_sets {
        out.extend_from_slice(&START);
        out.extend_from_slice(set);
    }
    let mut rest = avcc;
    while !rest.is_empty() {
        let (len, tail) = rest.split_first_chunk::<4>()?;
        let len = u32::from_be_bytes(*len) as usize;
        out.extend_from_slice(&START);
        out.extend_from_slice(tail.get(..len)?);
        rest = &tail[len..];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_nal_units() {
        let out = annex_b(&[0, 0, 0, 1, 0x65], &[vec![0x67]]).unwrap();
        assert_eq!(out, [0, 0, 0, 1, 0x67, 0, 0, 0, 1, 0x65]);
        assert!(annex_b(&[0, 0, 0, 9, 1], &[]).is_none());
    }

    #[test]
    fn hardware_encoder_makes_a_keyframe() {
        let bgra = u32::from_be_bytes(*b"BGRA");
        let surface = IOSurface::create(640, 360, bgra, 4).unwrap();
        let frame = Frame {
            image: Image::Surface(surface),
            captured: Instant::now(),
        };
        let mut encoder = VideoToolbox::new((640, 360)).unwrap();
        let data = encoder.encode(&frame, true).unwrap().unwrap();
        assert_eq!(data[..4], [0, 0, 0, 1]);
        assert_eq!(data[4] & 0x1F, 7, "starts with parameter sets");
        encoder.set_bitrate(2_000_000).unwrap();
    }
}
