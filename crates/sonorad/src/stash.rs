//! What sonorad read from Spotify, stashed on disk for its next run. Mareea runs sonorad only
//! while its app is open, so without this every launch read the library, the
//! track lists and the lyrics anew, where the old Music app's sonorad kept them for days. One JSON file,
//! `$HOME/.cache/sonora/sonorad-stash.json`, only for the owner, written whole or not at all, and
//! read back only for the account that wrote it by a sonorad that writes the same `VERSION`. What
//! goes in it, and how it is used, is `serve`'s.

use std::fs::{self, OpenOptions};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Raised whenever what serve stashes changes shape, so a stash of another shape is left unread, or
/// when what older ones hold is not to be shown any more (2: lyrics with impossible word times).
const VERSION: u32 = 2;
const FILE: &str = ".cache/sonora/sonorad-stash.json";

/// What this process wrote last, as a hash, so the same stash is not written again.
static LAST: AtomicU64 = AtomicU64::new(0);

/// The file: `{"version", "account", "written" (seconds since the epoch), "stash"}`.
#[derive(Deserialize)]
struct Read<T> {
    version: u32,
    account: String,
    written: u64,
    stash: T,
}

/// A stash read back, with what the log says of it.
pub struct Found<T> {
    pub account: String,
    pub stash: T,
    /// How long ago it was written.
    pub age: Duration,
    pub bytes: usize,
    pub took: Duration,
}

/// The last run's stash, or none when there is none, it cannot be read or it is of another shape.
/// Which account it is for the caller checks.
pub fn read<T: DeserializeOwned>() -> Option<Found<T>> {
    let began = Instant::now();
    let path = path();
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            log::warn!("stash: cannot read {}: {error}", path.display());
            return None;
        }
    };
    match serde_json::from_slice::<Read<T>>(&bytes) {
        Ok(read) if read.version != VERSION => {
            log::info!(
                "stash: {} is of another version, left unread",
                path.display()
            );
            None
        }
        Ok(read) => Some(Found {
            account: read.account,
            stash: read.stash,
            age: since_epoch().saturating_sub(Duration::from_secs(read.written)),
            bytes: bytes.len(),
            took: began.elapsed(),
        }),
        // another version's shape, or a broken file: the next write replaces it
        Err(error) => {
            log::info!(
                "stash: cannot read {}, left unread: {error}",
                path.display()
            );
            None
        }
    }
}

/// Writes `stash` for `account` in place of the last one, whole or not at all (the TV can lose
/// power at any moment), and answers its size; none when it is what this process wrote last.
pub fn write<T: Serialize>(account: &str, stash: &T) -> Result<Option<usize>> {
    let body = serde_json::to_vec(stash).context("cannot write the stash")?;
    let mut hasher = DefaultHasher::new();
    account.hash(&mut hasher);
    body.hash(&mut hasher);
    let hash = hasher.finish();
    if LAST.load(Ordering::Acquire) == hash {
        return Ok(None);
    }
    let path = path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("cannot make {}", dir.display()))?;
    }
    let account = serde_json::to_string(account).context("cannot write the stash")?;
    let written = since_epoch().as_secs();
    let mut json =
        format!(r#"{{"version":{VERSION},"account":{account},"written":{written},"stash":"#)
            .into_bytes();
    json.extend_from_slice(&body);
    json.push(b'}');
    let new = path.with_extension("new");
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)
        .and_then(|mut file| file.write_all(&json).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&new, &path))
        .with_context(|| format!("cannot keep {}", path.display()))?;
    LAST.store(hash, Ordering::Release);
    Ok(Some(json.len()))
}

fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
}

fn path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_owned());
    PathBuf::from(home).join(FILE)
}
