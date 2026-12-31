//! Persistent state. It holds nothing that could open a session with a host.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension, Result, params};
use sha2::{Digest, Sha256};
use srd_proto::bytes::Bytes;
use srd_proto::identity::{DeviceId, PublicKey};
use srd_proto::pairing::Secret;

pub struct Store(Mutex<Connection>);

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Self> {
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS device (
                 id BLOB PRIMARY KEY, public_key BLOB NOT NULL, last_seen INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS allowed (
                 device BLOB NOT NULL, peer BLOB NOT NULL, PRIMARY KEY (device, peer)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS enrol_token (
                 hash BLOB PRIMARY KEY, expires INTEGER NOT NULL
             ) WITHOUT ROWID;",
        )?;
        Ok(Self(Mutex::new(db)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Creates a single-use token. Only its hash is stored.
    pub fn create_token(&self, now: u64, lifetime: u64) -> Result<Secret> {
        let token = Secret::random();
        let db = self.db();
        db.execute("DELETE FROM enrol_token WHERE expires < ?1", [now as i64])?;
        db.execute(
            "INSERT INTO enrol_token VALUES (?1, ?2)",
            params![hash(&token), (now + lifetime) as i64],
        )?;
        Ok(token)
    }

    /// Registers a device, or returns false if it is unknown and has no valid token.
    pub fn admit(&self, key: &PublicKey, token: Option<&Secret>, now: u64) -> Result<bool> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let id = key.device_id();
        let known = tx.execute(
            "UPDATE device SET last_seen = ?2 WHERE id = ?1",
            params![id.0, now as i64],
        )? == 1;
        if !known {
            let Some(token) = token else { return Ok(false) };
            let used = tx.execute(
                "DELETE FROM enrol_token WHERE hash = ?1 AND expires >= ?2",
                params![hash(token), now as i64],
            )?;
            if used == 0 {
                return Ok(false);
            }
            tx.execute(
                "INSERT INTO device VALUES (?1, ?2, ?3)",
                params![id.0, key.0, now as i64],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn allow(&self, device: DeviceId, peer: DeviceId) -> Result<()> {
        let db = self.db();
        // The cap stops one device from filling the disk.
        db.execute(
            "INSERT OR IGNORE INTO allowed SELECT ?1, ?2
             WHERE (SELECT count(*) FROM allowed WHERE device = ?1) < 1000",
            params![device.0, peer.0],
        )?;
        Ok(())
    }

    pub fn revoke(&self, device: DeviceId, peer: DeviceId) -> Result<()> {
        self.db().execute(
            "DELETE FROM allowed WHERE device = ?1 AND peer = ?2",
            params![device.0, peer.0],
        )?;
        Ok(())
    }

    /// True only when both devices allow each other.
    pub fn mutual(&self, a: DeviceId, b: DeviceId) -> Result<bool> {
        self.db()
            .query_row(
                "SELECT 1 FROM allowed x JOIN allowed y ON x.device = y.peer AND x.peer = y.device
                 WHERE x.device = ?1 AND x.peer = ?2",
                params![a.0, b.0],
                |_| Ok(()),
            )
            .optional()
            .map(|r| r.is_some())
    }

    pub fn mutual_peers(&self, device: DeviceId) -> Result<Vec<DeviceId>> {
        self.db()
            .prepare_cached(
                "SELECT x.peer FROM allowed x
                 JOIN allowed y ON x.device = y.peer AND x.peer = y.device
                 WHERE x.device = ?1",
            )?
            .query_map([device.0], |row| row.get(0).map(Bytes))?
            .collect()
    }
}

fn hash(token: &Secret) -> [u8; 32] {
    Sha256::digest(token.0).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use srd_proto::identity::{Identity, SoftwareKey};

    #[test]
    fn tokens_work_once_and_expire() {
        let store = Store::in_memory().unwrap();
        let key = || SoftwareKey::generate().public_key();
        let (a, b, c) = (key(), key(), key());
        assert!(!store.admit(&a, None, 100).unwrap());

        let token = store.create_token(100, 60).unwrap();
        assert!(store.admit(&a, Some(&token), 160).unwrap());
        assert!(!store.admit(&b, Some(&token), 160).unwrap(), "reused");
        assert!(store.admit(&a, None, 999).unwrap(), "already registered");

        let token = store.create_token(100, 60).unwrap();
        assert!(!store.admit(&c, Some(&token), 161).unwrap(), "expired");
    }

    #[test]
    fn both_sides_must_allow() {
        let store = Store::in_memory().unwrap();
        let (a, b): (DeviceId, DeviceId) = (Bytes([1; 32]), Bytes([2; 32]));
        store.allow(a, b).unwrap();
        assert!(!store.mutual(a, b).unwrap());
        store.allow(b, a).unwrap();
        assert!(store.mutual(a, b).unwrap());
        assert_eq!(store.mutual_peers(a).unwrap(), vec![b]);
        store.revoke(b, a).unwrap();
        assert!(!store.mutual(a, b).unwrap());
    }
}
