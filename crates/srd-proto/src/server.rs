//! Messages between a device and `srd-server`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Error;
use crate::bytes::{Nonce, transcript};
use crate::identity::{DeviceId, Identity, PublicKey, Sig};
use crate::pairing::{PairAccept, PairRequest, Secret};
use crate::session::{Answer, Offer};

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum ToServer {
    Auth {
        #[ts(type = "string")]
        public_key: PublicKey,
        #[ts(type = "string")]
        signature: Sig,
        /// Needed only the first time a device connects.
        #[ts(type = "string | null")]
        enrol_token: Option<Secret>,
    },
    /// Accept signals from this device and show it when we are online.
    Allow {
        #[ts(type = "string")]
        device: DeviceId,
    },
    Revoke {
        #[ts(type = "string")]
        device: DeviceId,
    },
    Signal {
        #[ts(type = "string")]
        to: DeviceId,
        body: Signal,
    },
    /// Create a short-lived token for a new controller, to put in a QR code.
    CreateEnrolToken,
    GetIceServers,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum FromServer {
    Challenge {
        #[ts(type = "string")]
        nonce: Nonce,
        server_name: String,
    },
    Ready {
        #[ts(type = "Array<string>")]
        online: Vec<DeviceId>,
        ice_servers: Vec<IceServer>,
    },
    Presence {
        #[ts(type = "string")]
        device: DeviceId,
        online: bool,
    },
    Signal {
        #[ts(type = "string")]
        from: DeviceId,
        body: Signal,
    },
    EnrolToken {
        #[ts(type = "string")]
        token: Secret,
    },
    IceServers {
        ice_servers: Vec<IceServer>,
    },
    Error {
        code: ErrorCode,
        /// The device the failed message was meant for, if any.
        #[ts(type = "string | null")]
        device: Option<DeviceId>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ErrorCode {
    BadMessage,
    AuthFailed,
    EnrolmentRequired,
    PeerUnavailable,
    RateLimited,
    ReplacedByNewConnection,
    Internal,
}

/// Relayed without the server being able to forge or usefully alter it.
#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum Signal {
    PairRequest(PairRequest),
    PairAccept(PairAccept),
    PairReject,
    Offer(Offer),
    Answer(Answer),
    /// A trickled ICE candidate.
    Candidate {
        #[ts(type = "string")]
        session_id: Nonce,
        candidate: String,
    },
    End {
        #[ts(type = "string")]
        session_id: Nonce,
        reason: EndReason,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum EndReason {
    Closed,
    NotPaired,
    NotAllowed,
    Busy,
    CaptureUnavailable,
    UpdateRequired,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct IceServer {
    pub urls: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

fn auth_message(server_name: &str, nonce: &Nonce) -> Vec<u8> {
    transcript("srd-auth-v1", &[server_name.as_bytes(), &nonce.0])
}

/// `server_name` must be the name the device connected to, not one it was told,
/// so that one server cannot reuse a login on another.
pub fn sign_auth(me: &impl Identity, server_name: &str, nonce: &Nonce) -> Sig {
    me.sign(&auth_message(server_name, nonce))
}

pub fn verify_auth(
    key: &PublicKey,
    server_name: &str,
    nonce: &Nonce,
    sig: &Sig,
) -> Result<(), Error> {
    key.verify(&auth_message(server_name, nonce), sig)
}
