//! Fixed-size binary values, written as unpadded base64url in JSON.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Bytes<const N: usize>(pub [u8; N]);

pub type Nonce = Bytes<16>;

impl<const N: usize> Bytes<N> {
    pub fn random() -> Self {
        let mut b = [0; N];
        getrandom::fill(&mut b).expect("the operating system must provide randomness");
        Self(b)
    }

    pub fn parse(s: &str) -> Option<Self> {
        let v = URL_SAFE_NO_PAD.decode(s).ok()?;
        v.try_into().ok().map(Self)
    }
}

impl<const N: usize> std::fmt::Display for Bytes<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&URL_SAFE_NO_PAD.encode(self.0))
    }
}

impl<const N: usize> std::fmt::Debug for Bytes<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Values may be secrets, so debug output never shows them.
        write!(f, "Bytes<{N}>")
    }
}

impl<const N: usize> Serialize for Bytes<N> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de, const N: usize> Deserialize<'de> for Bytes<N> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| D::Error::custom("invalid base64url value"))
    }
}

/// Joins fields so that no two different lists give the same bytes.
pub(crate) fn transcript(label: &str, fields: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in std::iter::once(&label.as_bytes()).chain(fields) {
        let len = u32::try_from(field.len()).expect("fields are far below 4 GiB");
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(field);
    }
    out
}

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_is_unambiguous() {
        assert_ne!(
            transcript("a", &[b"bc", b"d"]),
            transcript("a", &[b"b", b"cd"])
        );
        assert_ne!(transcript("a", &[b""]), transcript("a", &[]));
    }

    #[test]
    fn json_round_trip_and_length_check() {
        let n = Nonce::random();
        let s = serde_json::to_string(&n).unwrap();
        assert_eq!(serde_json::from_str::<Nonce>(&s).unwrap(), n);
        assert!(serde_json::from_str::<Bytes<15>>(&s).is_err());
    }
}
