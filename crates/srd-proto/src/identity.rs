//! Device keys: ECDSA P-256.
//!
//! Public keys are 65-byte uncompressed points and signatures are 64-byte `r || s`,
//! the formats WebCrypto uses.

use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::Error;
use crate::bytes::{Bytes, sha256};

pub type PublicKey = Bytes<65>;
pub type Sig = Bytes<64>;
/// SHA-256 of the public key.
pub type DeviceId = Bytes<32>;

impl PublicKey {
    pub fn device_id(&self) -> DeviceId {
        Bytes(sha256(&self.0))
    }

    pub fn verify(&self, message: &[u8], sig: &Sig) -> Result<(), Error> {
        let key = VerifyingKey::from_sec1_bytes(&self.0).map_err(|_| Error::BadKey)?;
        let sig = Signature::from_slice(&sig.0).map_err(|_| Error::BadSignature)?;
        key.verify(message, &sig).map_err(|_| Error::BadSignature)
    }
}

/// Signs with a device key. Platforms with hardware keys implement this themselves.
pub trait Identity {
    fn public_key(&self) -> PublicKey;
    fn sign(&self, message: &[u8]) -> Sig;

    fn device_id(&self) -> DeviceId {
        self.public_key().device_id()
    }
}

/// A key held in memory. The caller stores it safely.
pub struct SoftwareKey(SigningKey);

impl SoftwareKey {
    pub fn generate() -> Self {
        loop {
            // Rejects the negligible fraction of values outside the curve order.
            let secret = Zeroizing::new(Bytes::<32>::random().0);
            if let Ok(key) = SigningKey::from_slice(secret.as_slice()) {
                return Self(key);
            }
        }
    }

    pub fn from_secret(secret: &[u8]) -> Result<Self, Error> {
        SigningKey::from_slice(secret)
            .map(Self)
            .map_err(|_| Error::BadKey)
    }

    pub fn secret(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(self.0.to_bytes().to_vec())
    }
}

impl Identity for SoftwareKey {
    fn public_key(&self) -> PublicKey {
        let point = self.0.verifying_key().to_encoded_point(false);
        Bytes(
            point
                .as_bytes()
                .try_into()
                .expect("uncompressed P-256 point"),
        )
    }

    fn sign(&self, message: &[u8]) -> Sig {
        let sig: Signature = self.0.sign(message);
        Bytes(sig.to_bytes().into())
    }
}

/// What a peer remembers about a paired device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub public_key: PublicKey,
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_and_verifies() {
        let key = SoftwareKey::generate();
        let sig = key.sign(b"hello");
        assert_eq!(key.public_key().verify(b"hello", &sig), Ok(()));
        assert_eq!(
            key.public_key().verify(b"hullo", &sig),
            Err(Error::BadSignature)
        );
        let other = SoftwareKey::generate().public_key();
        assert_eq!(other.verify(b"hello", &sig), Err(Error::BadSignature));
    }

    #[test]
    fn survives_storage() {
        let key = SoftwareKey::generate();
        let again = SoftwareKey::from_secret(&key.secret()).unwrap();
        assert_eq!(key.device_id(), again.device_id());
    }

    #[test]
    fn rejects_garbage_keys() {
        let bad: PublicKey = Bytes([4; 65]);
        assert_eq!(bad.verify(b"", &Bytes([1; 64])), Err(Error::BadKey));
    }
}
