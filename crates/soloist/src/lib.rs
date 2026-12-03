//! Spotify Soloist, the headless player Spotify publishes, as a second way to play Spotify.
//!
//! librespot asks for audio keys the way Spotify's desktop app does, and Spotify denies them to
//! some accounts. Soloist is Spotify's own client for third parties, so it plays for every
//! Premium account, lossless included. It is a separate program. Sonora downloads it from
//! Spotify on the listener's word, starts it with the listener's own API key and drives it over
//! the WebSocket it opens on loopback. It plays to the system's output by itself, so the
//! equalizer, the visualizer and the output setting do not reach its sound.
//!
//! It is off until the listener sets it up, in three steps `state` asks for in order: [`fetch`]
//! the program, take an API key, and [`pair`] the program with the account from one of Spotify's
//! own apps. [`set_up`] says whether all three are done. The listener can still switch Soloist
//! off, and the Spotify provider starts a Soloist engine instead of librespot's while [`ready`]
//! says it is both set up and on.
//!
//! It is a crate of its own rather than part of the Spotify provider, so `state` and `views`
//! reach it without naming a provider.

mod archive;
mod audio;
mod binary;
mod daemon;
mod pair;
mod player;
mod prefs;
mod wire;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use anyhow::{Context as _, Result};
use music::{Encoding, Offer, Quality, credentials};

pub use audio::{CACHE_MB, cached, clear_cache, trim_cache};
pub use binary::{Build, fetch, installed};
pub use daemon::stopped;
pub use pair::{Trouble, pair};
pub use player::{Engine, start};

/// Where the listener makes an API key, which only a Premium account can.
pub const DASHBOARD: &str = "https://developer.spotify.com/dashboard/soloist";

/// Spotify's terms of use, which running Soloist accepts.
pub const TERMS: &str = "https://www.spotify.com/legal/end-user-agreement/";

/// What the program is called on the account's device list. It differs from the name Sonora
/// lists itself under, so the listener can tell the two apart while pairing.
pub const DEVICE: &str = "Sonora Soloist";

/// The levels Soloist serves, best first. Lossless is a ceiling: Spotify serves the best the
/// account and the track have below it.
pub const QUALITIES: &[Offer] = &[
    Offer {
        quality: Quality::Lossless,
        encoding: Encoding::Flac {
            depth: 24,
            rate: 44_100,
        },
        up_to: true,
    },
    Offer {
        quality: Quality::High,
        encoding: Encoding::Vorbis { kbps: 320 },
        up_to: false,
    },
    Offer {
        quality: Quality::Normal,
        encoding: Encoding::Vorbis { kbps: 160 },
        up_to: false,
    },
    Offer {
        quality: Quality::Low,
        encoding: Encoding::Vorbis { kbps: 96 },
        up_to: false,
    },
];

const UNKNOWN: u8 = 0;
const READY: u8 = 1;
const UNREADY: u8 = 2;

/// What [`set_up`] last found, so asking again reads no files.
static STANDING: AtomicU8 = AtomicU8::new(UNKNOWN);

/// What [`enabled`] last found: `READY` while Soloist is switched on.
static SWITCH: AtomicU8 = AtomicU8::new(UNKNOWN);

/// What [`wanted`] last found: `READY` for a denied account, `UNREADY` for any other.
static DENIED: AtomicU8 = AtomicU8::new(UNKNOWN);

/// Whether a daemon runs and is signed in, which puts it on the account's device list.
static SIGNED_IN: AtomicBool = AtomicBool::new(false);

/// Whether a daemon runs and is signed in: it is then a device of its own on the account's device
/// list (see [`Engine::warm`]), even while it plays nothing.
pub fn signed_in() -> bool {
    SIGNED_IN.load(Ordering::Relaxed)
}

pub(crate) fn set_signed_in(on: bool) {
    SIGNED_IN.store(on, Ordering::Relaxed);
}

type VolumeFollower = Box<dyn Fn(u8) + Send + Sync>;

/// Who follows the daemon's volume (see [`follow_volume`]).
static VOLUME_FOLLOWER: std::sync::Mutex<Option<VolumeFollower>> = std::sync::Mutex::new(None);

/// Lets a volume one of Spotify's apps sets on the daemon stand instead of putting the host's
/// back, and tells `follower` each one (in percent, as the daemon reports it, ramp steps
/// included), for a host whose own volume is another one: sonorad leaves the TV's where it is and
/// keeps the daemon's stream at full level. An app's 0 is handed on, but the daemon
/// goes to 1, as its own 0 is the mute a skip uses. While it is muted for a skip its reports are
/// its own and are not handed on. Without a follower (Sonora) the app's own volume is
/// the one the listener sees.
pub fn follow_volume(follower: impl Fn(u8) + Send + Sync + 'static) {
    *VOLUME_FOLLOWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(follower));
}

/// Hands `volume` to the follower, if there is one. Says whether there was.
pub(crate) fn tell_volume(volume: u8) -> bool {
    match VOLUME_FOLLOWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
    {
        Some(follower) => {
            follower(volume);
            true
        }
        None => false,
    }
}

/// A track one of Spotify's apps started on the daemon, which the host did not ask for: a song
/// picked on a phone while the daemon plays, or played on it from idle.
#[derive(Clone, Debug)]
pub struct Pick {
    /// The Spotify track id.
    pub track: String,
    /// The URI of the album, playlist, artist or saved tracks it plays in, when the daemon says.
    pub context: Option<String>,
}

type Follower = Box<dyn Fn(Pick) + Send + Sync>;

/// Who follows picks (see [`follow_picks`]).
static FOLLOWER: std::sync::Mutex<Option<Follower>> = std::sync::Mutex::new(None);

/// Lets the daemon play what Spotify's apps start on it, and tells `follower`, which then loads
/// that track the usual way; the load joins the track already playing. Without a follower such a
/// track is stopped, as Sonora shows none of it. For a host driven from a phone (sonorad on a TV),
/// where the daemon is the device the phone talks to. A track not asked for within
/// `FOLLOW_PATIENCE` is stopped after all.
pub fn follow_picks(follower: impl Fn(Pick) + Send + Sync + 'static) {
    *FOLLOWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(follower));
}

pub(crate) fn follows_picks() -> bool {
    FOLLOWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some()
}

/// Hands `pick` to the follower, if there is one. Says whether there was.
pub(crate) fn tell_pick(pick: Pick) -> bool {
    match FOLLOWER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
    {
        Some(follower) => {
            follower(pick);
            true
        }
        None => false,
    }
}

/// How the daemon orders what it plays, as Spotify's apps show and set it (see [`follow_order`]).
/// Tracks are given by id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    Options {
        shuffle: bool,
        repeat: music::connect::Repeat,
    },
    /// What comes after `track`, which plays: first the tracks queued by hand, then the
    /// collection's, as far as the daemon lists them.
    Listing {
        track: String,
        queued: Vec<String>,
        upcoming: Vec<String>,
    },
}

type Orderly = Box<dyn Fn(Order) + Send + Sync>;

/// Who follows the daemon's order (see [`follow_order`]).
static ORDERLY: std::sync::Mutex<Option<Orderly>> = std::sync::Mutex::new(None);

/// Leaves shuffle and repeat to the daemon, as whoever steers it sets them, and tells `follower`
/// each change and what the daemon lists next, while it is the active device. The host keeps its
/// queue to that. Without a follower (Sonora) both are held off, as Sonora's queue has its own.
pub fn follow_order(follower: impl Fn(Order) + Send + Sync + 'static) {
    *ORDERLY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(follower));
}

pub(crate) fn follows_order() -> bool {
    ORDERLY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some()
}

/// Hands `order` to the follower, if there is one.
pub(crate) fn tell_order(order: Order) {
    if let Some(follower) = ORDERLY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
    {
        follower(order);
    }
}

/// The listener's saved tracks, as a collection to start a track inside (see [`start_inside`]).
pub const SAVED: &str = "spotify:collection";

type Starter = Box<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// Who starts a track inside its collection (see [`start_inside`]).
static STARTER: std::sync::Mutex<Option<Starter>> = std::sync::Mutex::new(None);

/// Has `starter` start a track (its URI) inside a collection (its URI, or [`SAVED`]) on the
/// daemon, the way Spotify's apps do over Spotify Connect: straight at the track, however far in.
/// The daemon's own `play` only starts a collection at its beginning, to be skipped forward from.
/// `starter` says whether it could ask; a track the daemon does not reach is played on its own.
pub fn start_inside(starter: impl Fn(&str, &str) -> bool + Send + Sync + 'static) {
    *STARTER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(starter));
}

/// Whether a host starts tracks inside their collections.
pub fn starts_inside() -> bool {
    STARTER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some()
}

/// Asks the host to start `track` inside `context`. Says whether it could, or `None` without one.
pub(crate) fn ask_start(track: &str, context: &str) -> Option<bool> {
    STARTER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|starter| starter(track, context))
}

/// Whether Spotify builds Soloist for this computer.
pub fn supported() -> bool {
    binary::archive().is_some()
}

/// Whether the setup is complete: the program is installed, an API key is stored and an
/// account is paired. The first call reads the disk and later ones answer from memory.
pub fn set_up() -> bool {
    match STANDING.load(Ordering::Relaxed) {
        READY => true,
        UNREADY => false,
        _ => recheck(),
    }
}

/// Whether the listener has Soloist switched on, which it is unless they switched it off. The
/// switch keeps the setup, so switching back on needs no pairing. The first call reads the disk.
pub fn enabled() -> bool {
    match SWITCH.load(Ordering::Relaxed) {
        READY => true,
        UNREADY => false,
        _ => {
            let on = !switched_off().is_file();
            let standing = match on {
                true => READY,
                false => UNREADY,
            };
            SWITCH.store(standing, Ordering::Relaxed);
            on
        }
    }
}

/// Switches Soloist on or off without touching its setup. Blocking.
pub fn enable(on: bool) -> Result<()> {
    let marker = switched_off();
    match on {
        true => match std::fs::remove_file(&marker) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("cannot remove {}", marker.display()));
            }
            _ => {}
        },
        false => std::fs::create_dir_all(home())
            .and_then(|()| std::fs::write(&marker, []))
            .with_context(|| format!("cannot write {}", marker.display()))?,
    }
    let standing = match on {
        true => READY,
        false => UNREADY,
    };
    SWITCH.store(standing, Ordering::Relaxed);
    Ok(())
}

/// Whether Soloist plays: it is set up and switched on. The Spotify provider starts a Soloist
/// engine while this holds. Cheap enough for a render once the disk has been read.
pub fn ready() -> bool {
    set_up() && enabled()
}

/// Whether Spotify denied this account an audio key the last time librespot asked for one,
/// which is when Soloist is worth offering unasked. It is remembered across runs, since a
/// denied account stays denied, and forgotten the first time librespot plays a track. The
/// first call reads the disk and later ones answer from memory.
pub fn wanted() -> bool {
    match DENIED.load(Ordering::Relaxed) {
        READY => true,
        UNREADY => false,
        _ => {
            let denied = denial().is_file();
            let standing = match denied {
                true => READY,
                false => UNREADY,
            };
            DENIED.store(standing, Ordering::Relaxed);
            denied
        }
    }
}

/// Remembers that Spotify denied the account an audio key. Blocking the first time.
pub fn denied() {
    if DENIED.swap(READY, Ordering::Relaxed) == READY {
        return;
    }
    let marker = denial();
    let written = std::fs::create_dir_all(home()).and_then(|()| std::fs::write(&marker, []));
    if let Err(error) = written {
        log::warn!("soloist: cannot remember the denied key: {error}");
    }
}

/// Forgets a denied key, now that librespot played a track. Blocking the first time.
pub fn granted() {
    if DENIED.swap(UNREADY, Ordering::Relaxed) == UNREADY {
        return;
    }
    std::fs::remove_file(denial()).ok();
}

/// Forgets what was read from the disk, so the next question reads it again. For after a
/// removal that failed halfway, when what is left is not what memory says.
pub fn reload() {
    for standing in [&STANDING, &SWITCH, &DENIED] {
        standing.store(UNKNOWN, Ordering::Relaxed);
    }
}

/// Removes what belongs to the account: the API key, the paired sign-in, the playback cache
/// and the memory of a denied key. Soloist is off from here on, and the program stays for the
/// next setup. Blocking.
pub fn forget() -> Result<()> {
    STANDING.store(UNREADY, Ordering::Relaxed);
    DENIED.store(UNREADY, Ordering::Relaxed);
    SWITCH.store(READY, Ordering::Relaxed);
    [home(), cache()]
        .iter()
        .try_for_each(|folder| clear(folder))
}

/// Removes everything [`forget`] does and the program too. Blocking.
pub fn remove() -> Result<()> {
    forget()?;
    binary::uninstall()
}

fn clear(folder: &Path) -> Result<()> {
    match std::fs::remove_dir_all(folder) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("cannot remove {}", folder.display())),
    }
}

/// Reads the disk for [`set_up`] and remembers the answer.
fn recheck() -> bool {
    let ready =
        supported() && binary::path().is_file() && key().is_some() && paired_account().is_some();
    let standing = match ready {
        true => READY,
        false => UNREADY,
    };
    STANDING.store(standing, Ordering::Relaxed);
    ready
}

/// The folder for what belongs to the account: the API key and the program's own sign-in.
fn home() -> PathBuf {
    credentials::dir("spotify").join("soloist")
}

/// The folder the program keeps its device identity and paired sign-in in.
fn data() -> PathBuf {
    home().join("data")
}

/// The folder a pairing is made in. It only takes the place of [`data`] once the pairing has
/// gone through, so a pairing that fails leaves the one before it as it was.
fn pairing() -> PathBuf {
    home().join("pairing")
}

/// The folder for the audio the program has fetched, which it can fetch again.
fn cache() -> PathBuf {
    credentials::root().join("soloist")
}

fn key_file() -> PathBuf {
    home().join("key")
}

/// The empty file whose presence says the listener switched Soloist off.
fn switched_off() -> PathBuf {
    home().join("off")
}

/// The empty file whose presence says Spotify denied this account an audio key.
fn denial() -> PathBuf {
    home().join("denied")
}

/// The stored API key, when there is one.
fn key() -> Option<String> {
    let key = std::fs::read_to_string(key_file()).ok()?;
    let key = key.trim();
    (!key.is_empty()).then(|| key.to_owned())
}

/// Stores the API key readable by the owner alone.
fn keep_key(key: &str) -> Result<()> {
    credentials::write(&key_file(), key.as_bytes())
}

/// The account the program is paired with. Its folder under `settings/Users` is the only place
/// the program writes that name down, as `<username>-user`.
fn paired_account() -> Option<String> {
    paired_in(&data())
}

/// The account a data folder holds a paired sign-in for.
fn paired_in(data: &Path) -> Option<String> {
    const SUFFIX: &str = "-user";
    std::fs::read_dir(data.join("settings").join("Users"))
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .find_map(|entry| {
            let name = entry.file_name();
            name.to_str()?.strip_suffix(SUFFIX).map(str::to_owned)
        })
}
