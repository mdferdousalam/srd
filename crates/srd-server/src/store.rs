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
                 id BLOB PRIMARY KEY, public_key BLOB NOT NULL, last_seen INTEGER NOT NULL,
                 can_invite INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS allowed (
                 device BLOB NOT NULL, peer BLOB NOT NULL, PRIMARY KEY (device, peer)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS enrol_token (
                 hash BLOB PRIMARY KEY, expires INTEGER NOT NULL, can_invite INTEGER NOT NULL
             ) WITHOUT ROWID;",
        )?;
        Ok(Self(Mutex::new(db)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Creates a single-use token for a computer, which may then invite controllers.
    pub fn create_token(&self, now: u64, lifetime: u64) -> Result<Secret> {
        self.new_token(now, lifetime, true)
    }

    /// Creates a token for a controller, or `None` if `device` may not invite others.
    pub fn invite(&self, device: DeviceId, now: u64, lifetime: u64) -> Result<Option<Secret>> {
        let allowed: Option<bool> = self
            .db()
            .query_row(
                "SELECT can_invite FROM device WHERE id = ?1",
                [device.0],
                |r| r.get(0),
            )
            .optional()?;
        if allowed != Some(true) {
            return Ok(None);
        }
        self.new_token(now, lifetime, false).map(Some)
    }

    pub fn is_registered(&self, device: DeviceId) -> Result<bool> {
        self.db()
            .prepare_cached("SELECT 1 FROM device WHERE id = ?1")?
            .exists([device.0])
    }

    /// Every device with its last login and whether it may invite others.
    pub fn devices(&self) -> Result<Vec<(DeviceId, u64, bool)>> {
        self.db()
            .prepare("SELECT id, last_seen, can_invite FROM device ORDER BY last_seen DESC")?
            .query_map([], |r| {
                Ok((Bytes(r.get(0)?), r.get::<_, i64>(1)? as u64, r.get(2)?))
            })?
            .collect()
    }

    pub fn remove(&self, device: DeviceId) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM device WHERE id = ?1", [device.0])?;
        tx.execute(
            "DELETE FROM allowed WHERE device = ?1 OR peer = ?1",
            [device.0],
        )?;
        tx.commit()
    }

    /// Only the hash is stored.
    fn new_token(&self, now: u64, lifetime: u64, can_invite: bool) -> Result<Secret> {
        let token = Secret::random();
        let db = self.db();
        db.execute("DELETE FROM enrol_token WHERE expires < ?1", [now as i64])?;
        db.execute(
            "INSERT INTO enrol_token VALUES (?1, ?2, ?3)",
            params![hash(&token), (now + lifetime) as i64, can_invite],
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
            let can_invite: Option<bool> = tx
                .query_row(
                    "DELETE FROM enrol_token WHERE hash = ?1 AND expires >= ?2 RETURNING can_invite",
                    params![hash(token), now as i64],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(can_invite) = can_invite else {
                return Ok(false);
            };
            tx.execute(
                "INSERT INTO device VALUES (?1, ?2, ?3, ?4)",
                params![id.0, key.0, now as i64, can_invite],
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
    fn controllers_cannot_invite_and_devices_can_be_removed() {
        let store = Store::in_memory().unwrap();
        let (host, phone) = (SoftwareKey::generate(), SoftwareKey::generate());
        let token = store.create_token(0, 60).unwrap();
        assert!(store.admit(&host.public_key(), Some(&token), 0).unwrap());
        let token = store.invite(host.device_id(), 0, 60).unwrap().unwrap();
        assert!(store.admit(&phone.public_key(), Some(&token), 0).unwrap());
        assert_eq!(store.invite(phone.device_id(), 0, 60).unwrap(), None);

        store.allow(host.device_id(), phone.device_id()).unwrap();
        store.allow(phone.device_id(), host.device_id()).unwrap();
        store.remove(phone.device_id()).unwrap();
        assert!(!store.is_registered(phone.device_id()).unwrap());
        assert!(!store.admit(&phone.public_key(), None, 0).unwrap());
        assert!(store.mutual_peers(host.device_id()).unwrap().is_empty());
        assert_eq!(store.devices().unwrap().len(), 1);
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
