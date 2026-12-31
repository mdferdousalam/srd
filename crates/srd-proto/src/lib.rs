//! Everything both ends of an SRD connection must agree on.
//!
//! `docs/PROTOCOL.md` describes the design. No I/O happens here.

pub mod bytes;
pub mod identity;
pub mod pairing;
pub mod peer;
pub mod server;
pub mod session;

/// Version of the peer protocol.
pub const PROTOCOL_VERSION: u32 = 1;

/// Largest signalling message accepted by any party.
pub const MAX_MESSAGE: usize = 64 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("malformed public key")]
    BadKey,
    #[error("signature check failed")]
    BadSignature,
    #[error("pairing proof check failed")]
    BadProof,
    #[error("message is too old or from the future")]
    Stale,
    #[error("message was already used")]
    Replayed,
    #[error("message is not for this device or session")]
    Mismatch,
    #[error("malformed pairing link")]
    BadLink,
}
