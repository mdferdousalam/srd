//! Turns remote input into local input, on its own thread.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use enigo::{Axis, Coordinate, Direction, Enigo, Keyboard, Mouse, Settings};
use srd_proto::peer::{Button, InputEvent, PointerMove};

use crate::keymap;

/// Position of a display on the desktop, in the system's own units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    fn place(&self, x: u16, y: u16) -> (i32, i32) {
        let scale = |v: u16, size: u32| {
            (u64::from(v) * u64::from(size.saturating_sub(1)) / u64::from(u16::MAX)) as i32
        };
        (
            self.x + scale(x, self.width),
            self.y + scale(y, self.height),
        )
    }
}

/// Where input ends up. Tests use a recording one.
pub trait Sink {
    fn key(&mut self, code: u16, down: bool) -> Result<(), String>;
    fn text(&mut self, text: &str) -> Result<(), String>;
    fn button(&mut self, button: Button, down: bool) -> Result<(), String>;
    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String>;
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), String>;
}

impl Sink for Enigo {
    fn key(&mut self, code: u16, down: bool) -> Result<(), String> {
        self.raw(code, direction(down)).map_err(|e| e.to_string())
    }

    fn text(&mut self, text: &str) -> Result<(), String> {
        Keyboard::text(self, text).map_err(|e| e.to_string())
    }

    fn button(&mut self, button: Button, down: bool) -> Result<(), String> {
        let button = match button {
            Button::Left => enigo::Button::Left,
            Button::Middle => enigo::Button::Middle,
            Button::Right => enigo::Button::Right,
        };
        Mouse::button(self, button, direction(down)).map_err(|e| e.to_string())
    }

    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String> {
        self.move_mouse(x, y, Coordinate::Abs)
            .map_err(|e| e.to_string())
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        for (amount, axis) in [(dx, Axis::Horizontal), (dy, Axis::Vertical)] {
            if amount != 0 {
                Mouse::scroll(self, amount, axis).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
}

fn direction(down: bool) -> Direction {
    if down {
        Direction::Press
    } else {
        Direction::Release
    }
}

/// Remembers what is held, so nothing stays pressed after a session.
pub struct Injector<S: Sink> {
    sink: S,
    area: Area,
    keys: BTreeSet<u16>,
    buttons: Vec<Button>,
    last_seq: Option<u32>,
    scroll: (f32, f32),
}

impl<S: Sink> Injector<S> {
    pub fn new(sink: S, area: Area) -> Self {
        Self {
            sink,
            area,
            keys: BTreeSet::new(),
            buttons: Vec::new(),
            last_seq: None,
            scroll: (0.0, 0.0),
        }
    }

    pub fn pointer(&mut self, m: PointerMove) -> Result<(), String> {
        // Wrapping comparison, so the counter may overflow.
        if self
            .last_seq
            .is_some_and(|last| m.seq.wrapping_sub(last) as i32 <= 0)
        {
            return Ok(());
        }
        self.last_seq = Some(m.seq);
        let (x, y) = self.area.place(m.x, m.y);
        self.sink.move_to(x, y)
    }

    pub fn event(&mut self, event: InputEvent) -> Result<(), String> {
        match event {
            InputEvent::Key { usage, down } => {
                let Some(code) = keymap::native(usage) else {
                    return Ok(());
                };
                if down {
                    self.keys.insert(code);
                } else if !self.keys.remove(&code) {
                    return Ok(());
                }
                self.sink.key(code, down)
            }
            InputEvent::Text { text } => self.sink.text(&text),
            InputEvent::Button { button, down, x, y } => {
                let (x, y) = self.area.place(x, y);
                self.sink.move_to(x, y)?;
                let held = self.buttons.iter().position(|b| *b == button);
                match (down, held) {
                    (true, None) => self.buttons.push(button),
                    (false, Some(i)) => {
                        self.buttons.remove(i);
                    }
                    _ => return Ok(()),
                }
                self.sink.button(button, down)
            }
            InputEvent::Scroll { dx, dy } => {
                if !dx.is_finite() || !dy.is_finite() {
                    return Ok(());
                }
                // Trackpads send fractions; keep the rest for the next event.
                self.scroll.0 += dx.clamp(-100.0, 100.0);
                self.scroll.1 += dy.clamp(-100.0, 100.0);
                let whole = (self.scroll.0.trunc(), self.scroll.1.trunc());
                self.scroll.0 -= whole.0;
                self.scroll.1 -= whole.1;
                self.sink.scroll(whole.0 as i32, whole.1 as i32)
            }
            InputEvent::ReleaseAll => self.release_all(),
        }
    }

    pub fn release_all(&mut self) -> Result<(), String> {
        let mut result = Ok(());
        for code in std::mem::take(&mut self.keys) {
            result = result.and(self.sink.key(code, false));
        }
        for button in std::mem::take(&mut self.buttons) {
            result = result.and(self.sink.button(button, false));
        }
        result
    }
}

enum Command {
    Event(InputEvent),
    Pointer(PointerMove),
    Area(Area),
}

/// Handle to the input thread. Dropping it releases everything held.
pub struct Input(Sender<Command>);

impl Input {
    /// `blocked` is called once if the operating system refuses input.
    pub fn start(area: Area, blocked: impl FnOnce(String) + Send + 'static) -> Self {
        let (tx, rx) = channel();
        thread::spawn(move || {
            let settings = Settings {
                open_prompt_to_get_permissions: true,
                ..Settings::default()
            };
            match Enigo::new(&settings) {
                Ok(enigo) => run(Injector::new(enigo, area), &rx),
                Err(e) => blocked(e.to_string()),
            }
        });
        Self(tx)
    }

    /// For test mode: writes input to the log and never touches this computer.
    pub fn log_only(area: Area) -> Self {
        let (tx, rx) = channel();
        thread::spawn(move || run(Injector::new(LogSink, area), &rx));
        Self(tx)
    }

    pub fn event(&self, e: InputEvent) {
        let _ = self.0.send(Command::Event(e));
    }

    pub fn pointer(&self, m: PointerMove) {
        let _ = self.0.send(Command::Pointer(m));
    }

    pub fn set_area(&self, area: Area) {
        let _ = self.0.send(Command::Area(area));
    }
}

struct LogSink;

impl Sink for LogSink {
    fn key(&mut self, code: u16, down: bool) -> Result<(), String> {
        tracing::info!("test input: key {code} {down}");
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<(), String> {
        tracing::info!("test input: text {text:?}");
        Ok(())
    }

    fn button(&mut self, button: Button, down: bool) -> Result<(), String> {
        tracing::info!("test input: button {button:?} {down}");
        Ok(())
    }

    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String> {
        tracing::info!("test input: move {x} {y}");
        Ok(())
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), String> {
        tracing::info!("test input: scroll {dx} {dy}");
        Ok(())
    }
}

fn run<S: Sink>(mut injector: Injector<S>, rx: &Receiver<Command>) {
    for command in rx {
        let result = match command {
            Command::Event(e) => injector.event(e),
            Command::Pointer(m) => injector.pointer(m),
            Command::Area(a) => {
                injector.area = a;
                Ok(())
            }
        };
        if let Err(e) = result {
            // Never log the event itself: it could be part of a password.
            tracing::warn!("input was not accepted: {e}");
        }
    }
    let _ = injector.release_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Log(Vec<String>);

    impl Sink for Log {
        fn key(&mut self, code: u16, down: bool) -> Result<(), String> {
            self.0.push(format!("key {code} {down}"));
            Ok(())
        }
        fn text(&mut self, text: &str) -> Result<(), String> {
            self.0.push(format!("text {text}"));
            Ok(())
        }
        fn button(&mut self, button: Button, down: bool) -> Result<(), String> {
            self.0.push(format!("{button:?} {down}"));
            Ok(())
        }
        fn move_to(&mut self, x: i32, y: i32) -> Result<(), String> {
            self.0.push(format!("move {x},{y}"));
            Ok(())
        }
        fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), String> {
            self.0.push(format!("scroll {dx},{dy}"));
            Ok(())
        }
    }

    fn injector() -> Injector<Log> {
        let area = Area {
            x: 100,
            y: 0,
            width: 1920,
            height: 1080,
        };
        Injector::new(Log::default(), area)
    }

    #[test]
    fn positions_cover_the_whole_display() {
        let mut i = injector();
        i.pointer(PointerMove { seq: 1, x: 0, y: 0 }).unwrap();
        i.pointer(PointerMove {
            seq: 2,
            x: 65535,
            y: 65535,
        })
        .unwrap();
        assert_eq!(i.sink.0, ["move 100,0", "move 2019,1079"]);
    }

    #[test]
    fn late_moves_are_ignored_even_when_the_counter_wraps() {
        let mut i = injector();
        for seq in [u32::MAX, u32::MAX - 1, 0, u32::MAX] {
            i.pointer(PointerMove { seq, x: 0, y: 0 }).unwrap();
        }
        assert_eq!(i.sink.0.len(), 2);
    }

    #[test]
    fn everything_held_is_released() {
        let mut i = injector();
        i.event(InputEvent::Key {
            usage: 0xE1,
            down: true,
        })
        .unwrap();
        i.event(InputEvent::Key {
            usage: 0x04,
            down: true,
        })
        .unwrap();
        i.event(InputEvent::Key {
            usage: 0x04,
            down: false,
        })
        .unwrap();
        let (button, down, x, y) = (Button::Left, true, 0, 0);
        i.event(InputEvent::Button { button, down, x, y }).unwrap();
        i.sink.0.clear();
        i.release_all().unwrap();
        let shift = keymap::native(0xE1).unwrap();
        assert_eq!(
            i.sink.0,
            [format!("key {shift} false"), "Left false".into()]
        );
        i.sink.0.clear();
        i.release_all().unwrap();
        assert!(i.sink.0.is_empty());
    }

    #[test]
    fn small_scrolls_add_up_and_bad_numbers_are_dropped() {
        let mut i = injector();
        for _ in 0..4 {
            i.event(InputEvent::Scroll { dx: 0.0, dy: 0.5 }).unwrap();
        }
        i.event(InputEvent::Scroll {
            dx: f32::NAN,
            dy: 1.0,
        })
        .unwrap();
        let moved: Vec<_> = i.sink.0.iter().filter(|s| *s != "scroll 0,0").collect();
        assert_eq!(moved, ["scroll 0,1", "scroll 0,1"]);
    }
}
