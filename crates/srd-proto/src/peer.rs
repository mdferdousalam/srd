//! Messages between a controller and a host, sent as JSON over data channels.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::pairing::Permissions;
use crate::server::EndReason;

/// Data channel names.
pub mod channel {
    pub const CONTROL: &str = "control";
    pub const INPUT: &str = "input";
    pub const POINTER: &str = "pointer";
    pub const CLIPBOARD: &str = "clipboard";
}

/// Largest clipboard text that is synchronised. Bigger text is skipped.
/// Largest text in one input event, so that stopping a session is immediate.
pub const MAX_TEXT: usize = 1024;
pub const MAX_CLIPBOARD: usize = 48 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ToHost {
    /// Always first. The host picks the highest version both sides know.
    Hello {
        min_version: u32,
        max_version: u32,
    },
    /// Sent every second. Without it for 3 seconds the host releases all keys.
    Ping {
        time: f64,
    },
    SelectDisplay {
        display: u32,
    },
    Request {
        id: u32,
        action: Action,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum FromHost {
    Hello {
        version: u32,
        name: String,
        os: String,
        permissions: Permissions,
        displays: Vec<Display>,
        display: Option<u32>,
    },
    /// Always last. The connection closes right after it.
    Goodbye {
        reason: EndReason,
    },
    Pong {
        time: f64,
    },
    DisplaySelected {
        display: u32,
    },
    /// Input is allowed but the operating system is blocking it.
    InputBlocked {
        reason: String,
    },
    Response {
        id: u32,
        result: Reply,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Display {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// Input that must arrive, in order.
///
/// Positions run from 0 to 65535 across the selected display.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum InputEvent {
    /// A physical key, as a USB HID keyboard usage.
    Key {
        usage: u16,
        down: bool,
    },
    /// Text from an on-screen keyboard, up to `MAX_TEXT` bytes.
    Text {
        text: String,
    },
    Button {
        button: Button,
        down: bool,
        x: u16,
        y: u16,
    },
    /// Scroll distance in lines. Positive is down and right.
    Scroll {
        dx: f32,
        dy: f32,
    },
    ReleaseAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// Sent on an unreliable channel. Hosts ignore a `seq` that is not newer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PointerMove {
    pub seq: u32,
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Clipboard {
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "do", rename_all = "snake_case")]
#[ts(export)]
pub enum Action {
    Stats,
    Processes,
    /// `start_time` stops a reused process ID from hitting the wrong program.
    Kill {
        pid: u32,
        #[ts(type = "number")]
        start_time: u64,
    },
    Power {
        op: PowerOp,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PowerOp {
    Lock,
    Sleep,
    Restart,
    ShutDown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum Reply {
    Done,
    NotAllowed,
    Failed { message: String },
    Stats(Stats),
    Processes { list: Vec<Process> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Stats {
    pub cpu_percent: f32,
    #[ts(type = "number")]
    pub memory_used: u64,
    #[ts(type = "number")]
    pub memory_total: u64,
    #[ts(type = "number")]
    pub disk_used: u64,
    #[ts(type = "number")]
    pub disk_total: u64,
    #[ts(type = "number")]
    pub uptime_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Process {
    pub pid: u32,
    #[ts(type = "number")]
    pub start_time: u64,
    pub name: String,
    pub cpu_percent: f32,
    #[ts(type = "number")]
    pub memory: u64,
}

impl Action {
    pub fn permitted(&self, p: &Permissions) -> bool {
        match self {
            Action::Stats | Action::Processes => p.view,
            Action::Kill { .. } => p.control,
            Action::Power { .. } => p.power,
        }
    }
}
