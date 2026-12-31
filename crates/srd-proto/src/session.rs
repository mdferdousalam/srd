//! Signed offers and answers.
//!
//! The SDP holds the DTLS fingerprint. Signing it stops the server from placing
//! itself between two paired devices.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::Error;
use crate::bytes::{Nonce, transcript};
use crate::identity::{DeviceId, Identity, PublicKey, Sig};

/// Allowed clock difference between two devices.
pub const MAX_SKEW_SECS: u64 = 120;

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Offer {
    #[ts(type = "string")]
    pub session_id: Nonce,
    /// Unix time in seconds.
    #[ts(type = "number")]
    pub timestamp: u64,
    #[ts(type = "string")]
    pub nonce: Nonce,
    pub sdp: String,
    #[ts(type = "string")]
    pub signature: Sig,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Answer {
    #[ts(type = "string")]
    pub session_id: Nonce,
    #[ts(type = "string")]
    pub offer_nonce: Nonce,
    #[ts(type = "string")]
    pub nonce: Nonce,
    pub sdp: String,
    #[ts(type = "string")]
    pub signature: Sig,
}

impl Offer {
    pub fn sign(me: &impl Identity, host: DeviceId, sdp: String, now: u64) -> Self {
        let (session_id, nonce) = (Nonce::random(), Nonce::random());
        let message = offer_message(me.device_id(), host, session_id, now, nonce, &sdp);
        Self {
            session_id,
            timestamp: now,
            nonce,
            signature: me.sign(&message),
            sdp,
        }
    }

    /// `controller` must come from the host's own list of paired devices.
    pub fn verify(
        &self,
        controller: &PublicKey,
        host: DeviceId,
        now: u64,
        seen: &mut ReplayGuard,
    ) -> Result<(), Error> {
        let message = offer_message(
            controller.device_id(),
            host,
            self.session_id,
            self.timestamp,
            self.nonce,
            &self.sdp,
        );
        controller.verify(&message, &self.signature)?;
        if now.abs_diff(self.timestamp) > MAX_SKEW_SECS {
            return Err(Error::Stale);
        }
        // Only valid messages reach the guard, so strangers cannot fill it.
        seen.check(self.session_id, now)
    }
}

impl Answer {
    pub fn sign(me: &impl Identity, controller: DeviceId, offer: &Offer, sdp: String) -> Self {
        let nonce = Nonce::random();
        let message = answer_message(controller, me.device_id(), offer, nonce, &sdp);
        Self {
            session_id: offer.session_id,
            offer_nonce: offer.nonce,
            nonce,
            signature: me.sign(&message),
            sdp,
        }
    }

    pub fn verify(
        &self,
        host: &PublicKey,
        controller: DeviceId,
        offer: &Offer,
    ) -> Result<(), Error> {
        if self.session_id != offer.session_id || self.offer_nonce != offer.nonce {
            return Err(Error::Mismatch);
        }
        let message = answer_message(controller, host.device_id(), offer, self.nonce, &self.sdp);
        host.verify(&message, &self.signature)
    }
}

fn offer_message(
    controller: DeviceId,
    host: DeviceId,
    session_id: Nonce,
    timestamp: u64,
    nonce: Nonce,
    sdp: &str,
) -> Vec<u8> {
    transcript(
        "srd-offer-v1",
        &[
            &controller.0,
            &host.0,
            &session_id.0,
            &timestamp.to_be_bytes(),
            &nonce.0,
            sdp.as_bytes(),
        ],
    )
}

fn answer_message(
    controller: DeviceId,
    host: DeviceId,
    offer: &Offer,
    nonce: Nonce,
    sdp: &str,
) -> Vec<u8> {
    transcript(
        "srd-answer-v1",
        &[
            &controller.0,
            &host.0,
            &offer.session_id.0,
            &offer.nonce.0,
            &nonce.0,
            sdp.as_bytes(),
        ],
    )
}

/// Remembers session IDs for as long as their timestamps stay acceptable.
#[derive(Default)]
pub struct ReplayGuard(HashMap<Nonce, u64>);

impl ReplayGuard {
    fn check(&mut self, id: Nonce, now: u64) -> Result<(), Error> {
        self.0.retain(|_, expires| *expires >= now);
        // A timestamp may be up to MAX_SKEW ahead, then stays valid for MAX_SKEW more.
        match self.0.insert(id, now + 2 * MAX_SKEW_SECS) {
            None => Ok(()),
            Some(_) => Err(Error::Replayed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::SoftwareKey;

    const NOW: u64 = 1_800_000_000;

    fn setup() -> (SoftwareKey, SoftwareKey, Offer) {
        let (controller, host) = (SoftwareKey::generate(), SoftwareKey::generate());
        let offer = Offer::sign(&controller, host.device_id(), "sdp-c".into(), NOW);
        (controller, host, offer)
    }

    #[test]
    fn full_exchange() {
        let (c, h, offer) = setup();
        let mut seen = ReplayGuard::default();
        offer
            .verify(&c.public_key(), h.device_id(), NOW + 5, &mut seen)
            .unwrap();
        let answer = Answer::sign(&h, c.device_id(), &offer, "sdp-h".into());
        answer
            .verify(&h.public_key(), c.device_id(), &offer)
            .unwrap();
    }

    #[test]
    fn a_server_cannot_change_the_offer() {
        let (c, h, offer) = setup();
        let check =
            |o: &Offer, host| o.verify(&c.public_key(), host, NOW, &mut ReplayGuard::default());
        let mut changed = offer.clone();
        changed.sdp = "a=fingerprint:sha-256 attacker".into();
        assert_eq!(check(&changed, h.device_id()), Err(Error::BadSignature));
        let mut changed = offer.clone();
        changed.timestamp += 1;
        assert_eq!(check(&changed, h.device_id()), Err(Error::BadSignature));
        // Redirecting it to another host fails too.
        let other = SoftwareKey::generate().device_id();
        assert_eq!(check(&offer, other), Err(Error::BadSignature));
    }

    #[test]
    fn a_server_cannot_change_or_reuse_the_answer() {
        let (c, h, offer) = setup();
        let answer = Answer::sign(&h, c.device_id(), &offer, "sdp-h".into());
        let mut changed = answer.clone();
        changed.sdp = "attacker".into();
        assert_eq!(
            changed.verify(&h.public_key(), c.device_id(), &offer),
            Err(Error::BadSignature)
        );
        let second = Offer::sign(&c, h.device_id(), "sdp-c".into(), NOW);
        assert_eq!(
            answer.verify(&h.public_key(), c.device_id(), &second),
            Err(Error::Mismatch)
        );
    }

    #[test]
    fn rejects_old_future_and_repeated_offers() {
        let (c, h, offer) = setup();
        let mut seen = ReplayGuard::default();
        let mut at = |now| offer.verify(&c.public_key(), h.device_id(), now, &mut seen);
        assert_eq!(at(NOW + MAX_SKEW_SECS + 1), Err(Error::Stale));
        assert_eq!(at(NOW - MAX_SKEW_SECS - 1), Err(Error::Stale));
        assert_eq!(at(NOW - MAX_SKEW_SECS), Ok(()));
        // Replay stays blocked for the whole time the timestamp is acceptable.
        assert_eq!(at(NOW + MAX_SKEW_SECS), Err(Error::Replayed));
    }
}
