//! The audio the program keeps on disk. It is started with a limit but goes past it while it runs
//! (1.3 GB of 512 MB on 2026-12-02), so a host short of space trims it itself.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The most audio the program keeps on disk, in megabytes. It keeps everything without a limit.
pub const CACHE_MB: u64 = 512;
/// The folder inside its cache folder the program spreads the audio over, two letters a shelf.
const SHELVES: &str = "cache";
/// What a file of audio ends in.
const AUDIO: &str = "file";

/// Once there are more than `over` megabytes of audio, removes what was played longest ago until the
/// rest is within the limit the program is started with, below which nothing goes. The program may be
/// running, but is best not playing: what was fetched or played last is the newest and stays, and what
/// went has to be fetched again. Blocking.
pub fn trim_cache(over: u64) {
    let (count, bytes) = trim(&super::cache().join(SHELVES), over << 20, CACHE_MB << 20);
    if count > 0 {
        log::info!(
            "soloist: removed {count} cached tracks, {} MB, to keep to {CACHE_MB} MB",
            bytes >> 20
        );
    }
}

/// How many bytes of audio it keeps now. Blocking.
pub fn cached() -> u64 {
    audio(&super::cache().join(SHELVES))
        .iter()
        .map(|(_, _, size)| size)
        .sum()
}

/// Removes all the audio but the newest `keep` megabytes, so that what plays and the song after it
/// stay, and says how many bytes went. Blocking.
pub fn clear_cache(keep: u64) -> u64 {
    let keep = keep << 20;
    let (count, bytes) = trim(&super::cache().join(SHELVES), keep, keep);
    log::info!("soloist: cleared {count} cached tracks, {} MB", bytes >> 20);
    bytes
}

/// Removes the oldest audio under `root`, once it is more than `over` bytes, until at most `limit`
/// are left. Says how many files and bytes went.
fn trim(root: &Path, over: u64, limit: u64) -> (usize, u64) {
    let mut kept = audio(root);
    let mut total: u64 = kept.iter().map(|(_, _, size)| size).sum();
    if total <= over {
        return (0, 0);
    }
    kept.sort_by_key(|(used, _, _)| *used);
    let (mut count, mut bytes) = (0, 0);
    for (_, path, size) in kept {
        if total <= limit {
            break;
        }
        if let Err(error) = fs::remove_file(&path) {
            log::warn!("soloist: cannot remove {}: {error}", path.display());
            continue;
        }
        total -= size;
        bytes += size;
        count += 1;
    }
    (count, bytes)
}

/// Every file of audio under `root`, with when it was last written and its size. That stands for when
/// it was last played: the program was seen to move it on for a track it already had.
fn audio(root: &Path) -> Vec<(SystemTime, PathBuf, u64)> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|shelf| fs::read_dir(shelf.path()).into_iter().flatten().flatten())
        .filter_map(|item| {
            let path = item.path();
            let metadata = item.metadata().ok()?;
            let is_audio = metadata.is_file() && path.extension().is_some_and(|end| end == AUDIO);
            let used = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            is_audio.then_some((used, path, metadata.len()))
        })
        .collect()
}
