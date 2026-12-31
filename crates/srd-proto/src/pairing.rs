//! Pairing: the host shows a link (usually as a QR code), the controller proves it
//! has seen it, and a person at the host confirms.

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use ts_rs::TS;

use crate::Error;
use crate::bytes::{Bytes, transcript};
use crate::identity::PublicKey;

pub type Secret = Bytes<16>;
pub type Proof = Bytes<32>;

/// How long a pairing link works, in seconds.
pub const LINK_LIFETIME_SECS: u64 = 120;
const SCHEME: &str = "srd://pair";

/// What a controller may do. Everything is off by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Permissions {
    pub view: bool,
    pub control: bool,
    pub clipboard: bool,
    pub files: bool,
    pub power: bool,
    pub terminal: bool,
}

impl Permissions {
    fn bits(self) -> u8 {
        [
            self.view,
            self.control,
            self.clipboard,
            self.files,
            self.power,
            self.terminal,
        ]
        .iter()
        .enumerate()
        .map(|(i, on)| u8::from(*on) << i)
        .sum()
    }
}

/// Contents of the QR code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingLink {
    /// Server address, such as `srd.example.com`.
    pub server: String,
    pub host_key: PublicKey,
    pub secret: Secret,
    /// Lets a new controller register with the server.
    pub enrol_token: Secret,
}

impl PairingLink {
    pub fn parse(link: &str) -> Result<Self, Error> {
        let rest = link.trim().strip_prefix(SCHEME).ok_or(Error::BadLink)?;
        let mut parts = rest.strip_prefix("?v=1&").ok_or(Error::BadLink)?.split('&');
        let mut field = |name: &str| {
            parts
                .next()
                .and_then(|p| p.strip_prefix(name)?.strip_prefix('='))
                .ok_or(Error::BadLink)
        };
        let server = field("s")?.to_owned();
        let valid = |c: char| c.is_ascii_alphanumeric() || ".-:[]".contains(c);
        if server.is_empty() || server.len() > 255 || !server.chars().all(valid) {
            return Err(Error::BadLink);
        }
        let link = Self {
            server,
            host_key: Bytes::parse(field("k")?).ok_or(Error::BadLink)?,
            secret: Bytes::parse(field("p")?).ok_or(Error::BadLink)?,
            enrol_token: Bytes::parse(field("e")?).ok_or(Error::BadLink)?,
        };
        parts.next().is_none().then_some(link).ok_or(Error::BadLink)
    }
}

impl std::fmt::Display for PairingLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{SCHEME}?v=1&s={}&k={}&p={}&e={}",
            self.server, self.host_key, self.secret, self.enrol_token
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PairRequest {
    #[ts(type = "string")]
    pub public_key: PublicKey,
    pub name: String,
    #[ts(type = "string")]
    pub proof: Proof,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PairAccept {
    pub host_name: String,
    pub permissions: Permissions,
    #[ts(type = "string")]
    pub proof: Proof,
}

impl PairRequest {
    pub fn new(link: &PairingLink, controller: PublicKey, name: String) -> Self {
        let proof = request_proof(&link.secret, &link.host_key, &controller, &name);
        Self {
            public_key: controller,
            name,
            proof,
        }
    }

    pub fn verify(&self, secret: &Secret, host: &PublicKey) -> Result<(), Error> {
        let want = request_proof(secret, host, &self.public_key, &self.name);
        check(&want, &self.proof)
    }
}

impl PairAccept {
    pub fn new(
        secret: &Secret,
        host: &PublicKey,
        controller: &PublicKey,
        host_name: String,
        permissions: Permissions,
    ) -> Self {
        let proof = accept_proof(secret, host, controller, &host_name, permissions);
        Self {
            host_name,
            permissions,
            proof,
        }
    }

    pub fn verify(&self, link: &PairingLink, controller: &PublicKey) -> Result<(), Error> {
        let want = accept_proof(
            &link.secret,
            &link.host_key,
            controller,
            &self.host_name,
            self.permissions,
        );
        check(&want, &self.proof)
    }
}

/// Six digits that both devices show. If they match, the request came from the
/// device in the person's hand and not from someone else who saw the link.
pub fn pairing_code(host: &PublicKey, controller: &PublicKey) -> String {
    let hash = Sha256::digest(transcript("srd-pair-code-v1", &[&host.0, &controller.0]));
    let number = u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]) % 1_000_000;
    format!("{:03} {:03}", number / 1000, number % 1000)
}

fn request_proof(secret: &Secret, host: &PublicKey, controller: &PublicKey, name: &str) -> Proof {
    let fields: [&[u8]; 3] = [&host.0, &controller.0, name.as_bytes()];
    mac(secret, &transcript("srd-pair-request-v1", &fields))
}

fn accept_proof(
    secret: &Secret,
    host: &PublicKey,
    controller: &PublicKey,
    name: &str,
    permissions: Permissions,
) -> Proof {
    let bits = [permissions.bits()];
    let fields: [&[u8]; 4] = [&host.0, &controller.0, name.as_bytes(), &bits];
    mac(secret, &transcript("srd-pair-accept-v1", &fields))
}

fn mac(secret: &Secret, message: &[u8]) -> Proof {
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret.0).expect("HMAC accepts any key length");
    mac.update(message);
    Bytes(mac.finalize().into_bytes().into())
}

fn check(want: &Proof, got: &Proof) -> Result<(), Error> {
    bool::from(want.0.ct_eq(&got.0))
        .then_some(())
        .ok_or(Error::BadProof)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{Identity, SoftwareKey};

    fn link(host: &SoftwareKey) -> PairingLink {
        PairingLink {
            server: "srd.example.com:8443".into(),
            host_key: host.public_key(),
            secret: Bytes::random(),
            enrol_token: Bytes::random(),
        }
    }

    #[test]
    fn full_exchange() {
        let (host, phone) = (SoftwareKey::generate(), SoftwareKey::generate());
        let link = link(&host);
        let scanned = PairingLink::parse(&link.to_string()).unwrap();
        assert_eq!(scanned, link);

        let request = PairRequest::new(&scanned, phone.public_key(), "Phone".into());
        request.verify(&link.secret, &host.public_key()).unwrap();

        let grant = Permissions {
            view: true,
            ..Default::default()
        };
        let accept = PairAccept::new(
            &link.secret,
            &host.public_key(),
            &phone.public_key(),
            "Mac".into(),
            grant,
        );
        accept.verify(&scanned, &phone.public_key()).unwrap();

        let mut raised = accept.clone();
        raised.permissions.control = true;
        assert_eq!(
            raised.verify(&scanned, &phone.public_key()),
            Err(Error::BadProof)
        );
    }

    #[test]
    fn a_server_without_the_secret_cannot_pair_itself() {
        let (host, phone, evil) = (
            SoftwareKey::generate(),
            SoftwareKey::generate(),
            SoftwareKey::generate(),
        );
        let link = link(&host);
        let mut request = PairRequest::new(&link, phone.public_key(), "Phone".into());
        request.public_key = evil.public_key();
        assert_eq!(
            request.verify(&link.secret, &host.public_key()),
            Err(Error::BadProof)
        );
    }

    #[test]
    fn rejects_malformed_links() {
        let good = link(&SoftwareKey::generate()).to_string();
        for bad in [
            String::new(),
            good.replace("srd://", "http://"),
            good.replace("v=1", "v=2"),
            good.replace("srd.example.com", "a@b/c"),
            format!("{good}&x=1"),
            good[..good.len() - 4].to_owned(),
        ] {
            assert_eq!(PairingLink::parse(&bad), Err(Error::BadLink), "{bad}");
        }
    }
}
