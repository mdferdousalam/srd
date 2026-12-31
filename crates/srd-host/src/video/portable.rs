//! Works on every system, using the CPU for encoding.

use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use openh264::OpenH264API;
use openh264::encoder::{
    BitRate, Encoder as Codec, EncoderConfig, FrameRate, FrameType, IntraFramePeriod,
    RateControlMode, UsageType,
};
use openh264::formats::{RgbaSliceU8, YUVBuffer};
use xcap::{FrameReceiver, Monitor, VideoRecorder};

use super::{Capture, Encoder, Frame, Image, Parts, fit};

const MAX_SIZE: (u32, u32) = (1920, 1200);
const FPS: u32 = 30;
const MAX_BITRATE: u32 = 8_000_000;

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn open(display: u32) -> Result<Parts, String> {
    let monitor = Monitor::all()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|m| m.id().is_ok_and(|id| id == display))
        .ok_or("the display is gone")?;
    let (recorder, frames) = record(&monitor).map_err(|e| e.to_string())?;
    recorder.start().map_err(|e| e.to_string())?;
    let encoder = OpenH264::new(super::START_BITRATE)?;
    Ok((
        Box::new(Screen {
            recorder,
            frames,
            next: Instant::now(),
        }),
        Box::new(encoder),
    ))
}

#[cfg(any(target_os = "macos", windows))]
fn record(monitor: &Monitor) -> xcap::XCapResult<(VideoRecorder, FrameReceiver)> {
    monitor.video_recorder_with_options(xcap::VideoRecorderOptions::default().fps(FPS))
}

/// The library has no frame rate limit here, so `Screen` keeps the pace.
#[cfg(not(any(target_os = "macos", windows)))]
fn record(monitor: &Monitor) -> xcap::XCapResult<(VideoRecorder, FrameReceiver)> {
    monitor.video_recorder()
}

struct Screen {
    recorder: VideoRecorder,
    frames: FrameReceiver,
    /// When the next frame is due.
    next: Instant,
}

impl Capture for Screen {
    fn next(&mut self, timeout: Duration) -> Result<Option<Frame>, String> {
        std::thread::sleep(self.next.saturating_duration_since(Instant::now()));
        match self.frames.recv_timeout(timeout) {
            Ok(mut f) => {
                // Frames that waited here are old. Only the newest is worth sending.
                while let Ok(newer) = self.frames.try_recv() {
                    f = newer;
                }
                self.next = Instant::now() + Duration::from_secs(1) / (FPS + 3);
                Ok(Some(Frame {
                    image: Image::Rgba {
                        width: f.width,
                        height: f.height,
                        data: f.raw,
                    },
                    captured: Instant::now(),
                }))
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err("screen capture ended".into()),
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.recorder.stop();
    }
}

pub struct OpenH264 {
    codec: Codec,
    bps: u32,
    size: Option<(u32, u32)>,
}

impl OpenH264 {
    pub fn new(bps: u32) -> Result<Self, String> {
        let bps = bps.min(MAX_BITRATE);
        // Patent note: this builds OpenH264 from source. See docs/ARCHITECTURE.md.
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(bps))
            .max_frame_rate(FrameRate::from_hz(FPS as f32))
            .intra_frame_period(IntraFramePeriod::auto())
            .skip_frames(true);
        let codec = Codec::with_api_config(OpenH264API::from_source(), config)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            codec,
            bps,
            size: None,
        })
    }
}

impl Encoder for OpenH264 {
    fn encode(&mut self, frame: &Frame, keyframe: bool) -> Result<Option<Vec<u8>>, String> {
        #[allow(irrefutable_let_patterns)]
        let Image::Rgba {
            width,
            height,
            data,
        } = &frame.image
        else {
            return Err("unsupported image format".into());
        };
        let size = fit(*width, *height, MAX_SIZE);
        let scaled;
        let pixels = if size == (*width, *height) {
            data
        } else {
            scaled = shrink(data, (*width, *height), size);
            &scaled
        };
        if keyframe || self.size != Some(size) {
            self.codec.force_intra_frame();
            self.size = Some(size);
        }
        let source = RgbaSliceU8::new(pixels, (size.0 as usize, size.1 as usize));
        let yuv = YUVBuffer::from_rgba8_source(source);
        let out = self.codec.encode(&yuv).map_err(|e| e.to_string())?;
        if matches!(out.frame_type(), FrameType::Skip | FrameType::Invalid) {
            return Ok(None);
        }
        let data = out.to_vec();
        Ok((!data.is_empty()).then_some(data))
    }

    fn set_bitrate(&mut self, bps: u32) -> Result<(), String> {
        // The new encoder starts with a keyframe, so avoid pointless changes.
        if bps.min(MAX_BITRATE) != self.bps {
            *self = Self::new(bps)?;
        }
        Ok(())
    }
}

/// Averages source pixels, which keeps text readable.
fn shrink(data: &[u8], from: (u32, u32), to: (u32, u32)) -> Vec<u8> {
    let range = |i: u32, from: u32, to: u32| {
        let start = u64::from(i) * u64::from(from) / u64::from(to);
        let end = u64::from(i + 1) * u64::from(from) / u64::from(to);
        start as usize..(end.max(start + 1)).min(u64::from(from)) as usize
    };
    let columns: Vec<_> = (0..to.0).map(|x| range(x, from.0, to.0)).collect();
    let mut out = Vec::with_capacity(to.0 as usize * to.1 as usize * 4);
    for y in 0..to.1 {
        let rows = range(y, from.1, to.1);
        for column in &columns {
            let mut sum = [0u32; 3];
            for row in rows.clone() {
                let start = (row * from.0 as usize + column.start) * 4;
                for pixel in data[start..start + column.len() * 4].as_chunks::<4>().0 {
                    for (total, value) in sum.iter_mut().zip(pixel) {
                        *total += u32::from(*value);
                    }
                }
            }
            let n = (rows.len() * column.len()) as u32;
            out.extend_from_slice(&[
                (sum[0] / n) as u8,
                (sum[1] / n) as u8,
                (sum[2] / n) as u8,
                255,
            ]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_by_averaging() {
        let pixels: Vec<u8> = [0u8, 100, 200, 100]
            .iter()
            .flat_map(|v| [*v, *v, *v, 255])
            .collect();
        assert_eq!(shrink(&pixels, (2, 2), (1, 1)), [100, 100, 100, 255]);
        assert_eq!(shrink(&[7; 5 * 3 * 4], (5, 3), (4, 2)).len(), 4 * 2 * 4);
    }

    #[test]
    fn encodes_a_keyframe_with_parameter_sets() {
        let frame = Frame {
            image: Image::Rgba {
                width: 320,
                height: 180,
                data: vec![90; 320 * 180 * 4],
            },
            captured: Instant::now(),
        };
        let mut encoder = OpenH264::new(1_000_000).unwrap();
        let data = encoder.encode(&frame, true).unwrap().unwrap();
        let types: Vec<u8> = data
            .windows(5)
            .filter(|w| w[..4] == [0, 0, 0, 1])
            .map(|w| w[4] & 0x1F)
            .collect();
        assert!(
            types.starts_with(&[7, 8]) && types.contains(&5),
            "{types:?}"
        );
    }
}
