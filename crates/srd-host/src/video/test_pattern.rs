use std::thread;
use std::time::{Duration, Instant};

use super::{Capture, Frame, Image};

pub const SIZE: (u32, u32) = (640, 360);
const PERIOD: Duration = Duration::from_millis(33);

pub struct Pattern {
    count: u32,
    next: Instant,
}

impl Pattern {
    pub fn new() -> Self {
        Self {
            count: 0,
            next: Instant::now(),
        }
    }
}

impl Capture for Pattern {
    fn next(&mut self, _: Duration) -> Result<Option<Frame>, String> {
        thread::sleep(self.next.saturating_duration_since(Instant::now()));
        self.next = (self.next + PERIOD).max(Instant::now());
        self.count = self.count.wrapping_add(1);
        let (width, height) = SIZE;
        let shift = self.count.wrapping_mul(4);
        let data = (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    let v = x.wrapping_add(shift);
                    [
                        v as u8,
                        (y / 2) as u8,
                        if (v / 32) % 2 == 0 { 200 } else { 40 },
                        255,
                    ]
                })
            })
            .collect();
        Ok(Some(Frame {
            image: Image::Rgba {
                width,
                height,
                data,
            },
            captured: Instant::now(),
        }))
    }
}
