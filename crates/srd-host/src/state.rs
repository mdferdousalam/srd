//! The host's identity and its list of paired controllers.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use srd_proto::bytes::Bytes;
use srd_proto::identity::{DeviceId, Peer, SoftwareKey};
use srd_proto::pairing::Permissions;

/// The log starts over at this size and keeps one older file.
const MAX_LOG: u64 = 5_000_000;

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub server: String,
    pub name: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Paired {
    #[serde(flatten)]
    pub peer: Peer,
    pub permissions: Permissions,
}

pub struct State {
    dir: PathBuf,
    pub key: SoftwareKey,
    pub settings: Settings,
    paired: Mutex<BTreeMap<String, Paired>>,
    removed: Mutex<BTreeSet<String>>,
}

impl State {
    /// Creates a new identity. Fails if one already exists.
    pub fn create(dir: &Path, settings: &Settings) -> io::Result<()> {
        private_dir(dir)?;
        if dir.join("key").exists() {
            let message = format!("already set up; remove {} to start again", dir.display());
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, message));
        }
        write_private(
            &dir.join("settings.json"),
            &serde_json::to_vec_pretty(settings)?,
        )?;
        write_private(&dir.join("key"), &SoftwareKey::generate().secret())
    }

    pub fn load(dir: &Path) -> io::Result<Self> {
        let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
        let key = fs::read(dir.join("key"))
            .map_err(|e| io::Error::new(e.kind(), format!("not set up yet ({e})")))?;
        let paired = match fs::read(dir.join("paired.json")) {
            Ok(b) => serde_json::from_slice(&b)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e),
        };
        let removed = match fs::read(dir.join("removed.json")) {
            Ok(b) => serde_json::from_slice(&b)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeSet::new(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            dir: dir.to_owned(),
            key: SoftwareKey::from_secret(&key).map_err(|_| invalid("the key file is damaged"))?,
            settings: serde_json::from_slice(&fs::read(dir.join("settings.json"))?)?,
            paired: Mutex::new(paired),
            removed: Mutex::new(removed),
        })
    }

    pub fn paired(&self) -> Vec<(DeviceId, Paired)> {
        let paired = self.paired.lock().unwrap();
        paired
            .iter()
            .filter_map(|(id, p)| Some((Bytes::parse(id)?, p.clone())))
            .collect()
    }

    pub fn find(&self, id: DeviceId) -> Option<Paired> {
        self.paired.lock().unwrap().get(&id.to_string()).cloned()
    }

    pub fn save_paired(&self, id: DeviceId, paired: Paired) -> io::Result<()> {
        self.change(|all| {
            all.insert(id.to_string(), paired);
        })?;
        self.set_removed(id, false)
    }

    pub fn remove(&self, id: DeviceId) -> io::Result<()> {
        self.change(|all| {
            all.remove(&id.to_string());
        })?;
        self.set_removed(id, true)
    }

    /// Devices the server must forget too, even if it was offline at the time.
    pub fn removed(&self) -> Vec<DeviceId> {
        let removed = self.removed.lock().unwrap();
        removed.iter().filter_map(|id| Bytes::parse(id)).collect()
    }

    fn set_removed(&self, id: DeviceId, on: bool) -> io::Result<()> {
        let mut removed = self.removed.lock().unwrap();
        let id = id.to_string();
        let changed = if on {
            removed.insert(id)
        } else {
            removed.remove(&id)
        };
        if changed {
            write_private(
                &self.dir.join("removed.json"),
                &serde_json::to_vec(&*removed)?,
            )?;
        }
        Ok(())
    }

    fn change(&self, f: impl FnOnce(&mut BTreeMap<String, Paired>)) -> io::Result<()> {
        let mut paired = self.paired.lock().unwrap();
        let mut next = paired.clone();
        f(&mut next);
        write_private(
            &self.dir.join("paired.json"),
            &serde_json::to_vec_pretty(&next)?,
        )?;
        *paired = next;
        Ok(())
    }

    /// Appends one line to the audit log.
    pub fn audit(&self, event: &str, device: Option<DeviceId>, detail: &str) {
        let line = serde_json::json!({
            "time": crate::unix_now(),
            "event": event,
            "device": device.map(|d| d.to_string()),
            "detail": detail,
        });
        let path = self.dir.join("audit.log");
        if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG) {
            let _ = fs::rename(&path, self.dir.join("audit.old.log"));
        }
        let result = options()
            .append(true)
            .create(true)
            .open(path)
            .and_then(|mut f| writeln!(f, "{line}"));
        if let Err(e) = result {
            tracing::error!("cannot write the audit log: {e}");
        }
    }
}

pub fn default_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("SRD_HOME") {
        return Ok(dir.into());
    }
    let var = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))
    };
    base.map(|b| b.join("srd-host"))
        .ok_or_else(|| io::Error::other("no home folder"))
}

fn private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Files that only this user may read. On Windows the profile folder ensures that.
fn options() -> fs::OpenOptions {
    #[allow(unused_mut)]
    let mut o = fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

/// Replaces the file in one step, so a crash cannot leave half of it.
fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("new");
    let mut file = options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temporary)?;
    file.write_all(data)?;
    file.sync_all()?;
    fs::rename(temporary, path)
}
