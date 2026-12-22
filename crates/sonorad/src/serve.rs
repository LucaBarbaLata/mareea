//! `sonorad serve`: HTTP + WebSocket API over Sonora's Spotify backend, for the TV UI.
//!
//! GET  /api/me | /api/home | /api/playlists | /api/liked | /api/state
//! GET  /api/playlist/{id} | /api/album/{id} | /api/search?q=
//! GET  /api/albums | /api/artists  the saved albums and the followed artists, the latest first
//! POST /api/album/save?id=&saved=true|false | /api/artist/follow?id=&saved=true|false
//! GET  /api/artist/{id}      top 5 songs, own albums most popular first, how many songs it plays
//! GET  /api/genres            Spotify's browse categories, for Search while its box is empty
//! GET  /api/genre/{id}        one category's page: rows of playlists, albums and artists, like Home
//! GET  /api/lyrics[?id=]      lyrics of the current (or a queued) track, best source first
//! GET  /api/queue[?limit=]    the queue from the current track on; POST /api/jump?index=[&track=]
//! POST /api/queue/add?id=[&next=true]  a song into the queue: after the ones queued so far, or next
//! GET  /api/track/{id}        what a song's menu needs: liked, its artists (with pictures), its album
//! GET  /api/radio/{id}        a song's radio, the song first, or that of `album:<id>`, `playlist:<id>` or
//!                     `artist:<id>` (played with play?kind=radio&id=&index=)
//! POST /api/jam/start | /api/jam/end; GET /api/jam/qr  the code that invites to it, as an SVG
//! POST /api/playlist/add?playlist=&id=  a song into one of the listener's playlists (not twice)
//! POST /api/playlist/remove?playlist=&id=  a song out of one
//! POST /api/playlist/new?name=&id=  a playlist of the listener's with that song in it
//! POST /api/play?kind=playlist|album|artist|liked|search|track|radio&id=&q=&index=[&track=][&shuffle=]
//!                     (radio: a song's; track: the song the UI shows at index, if the list changed)
//! POST /api/pause | /api/resume | /api/toggle | /api/next | /api/prev
//! POST /api/seek?ms= | /api/volume?v=0..1   (the TV's own volume on webOS, up by 10 at a time and as
//!                     far as the settings say, else a software gain)
//! POST /api/shuffle?on=true|false | /api/repeat?mode=off|all|one | /api/like?saved=true|false[&id=]
//! POST /api/perf/run[?tv=true|false][&pages=true][&sheets=true]  runs the UI's bench on every open screen
//! POST /api/perf      (body: text)     what a bench measured, written to the log
//! GET  /api/settings  what the Settings page shows; POST with {"<name>": <value>} changes some of it
//! GET  /api/update    the newer Mareea there is, if any
//! GET  /api/about     versions, the TV, memory and disk; POST /api/cache/clear  Soloist's kept songs
//! POST /api/ui?shown=true|false  the TV app came on screen or left it (left, sonorad ends)
//! POST /api/here          moves what plays on another device to this one
//! POST /api/sleep?min=    stops the music and turns the TV off after so many minutes, once the song
//!                     that plays then ends (0: not any more); /api/sleep?song=true  once this one ends
//! GET  /ws  -> status JSON on connect and on every change, {"settings":{..}} the same way,
//!              {"toast":".."} to show, or {"perf":{..}} to start a bench
//! The TV's volume and the one Spotify's apps show for it are apart: neither moves the other.
//! Spotify Connect: the TV shows up on the account's device list as $SONORAD_NAME
//! (default "LG webOS TV (Mareea)"). While another of the account's devices plays (a phone),
//! the status is that playback (`remote` names the device), and pause, resume, toggle, next,
//! prev, seek, shuffle, repeat and queue/add steer that device instead of this one.
//! Anything else is served from $SONORAD_UI (default ./ui).
//! It lives only as long as Mareea: the app starts it (`bin/start.sh`), and it stops the
//! music and ends once the app leaves the screen or no page of it stays connected (`App::quit`).

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, anyhow};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use logic::station;
use music::connect::{
    Collection, Command, Connect, Device, DeviceKind, Event, Jam, Naming, QueuedTrack,
    Repeat as RemoteRepeat, Request, Roster, Snapshot, Start,
};
use music::equalizer::{Curve, EqualizerWriter};
use music::{
    Album, Analyzer, ArtistFacts, GenreItem, GenreSection, Lyrics, LyricsHit, LyricsLine,
    LyricsProvider, LyricsQuery, LyricsWord, Meter, MusicApi, PlaybackConfig, PlaybackEvent,
    Player, Playlist, ProviderSession, Quality, RadioSeed, ReleaseType, SavedArtist, Track,
    TrackKey, Transcode,
};
use qrcodegen::{QrCode, QrCodeEcc};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, broadcast};
use tower_http::services::ServeDir;

use crate::about::{self, About};
use crate::lossless::{Lossless, LosslessDto, Stage};
use crate::settings::Settings;
use crate::tv_volume::TvVolume;
use crate::update::Newer;

/// Sonora's default lyrics order for the sources sonorad asks.
pub const LYRICS_PRIORITY: [&str; 4] = ["Spotify", "Apple Music", "Musixmatch", "LrcLib"];
const LYRICS_TIMEOUT: Duration = Duration::from_secs(8);
/// What Soloist is started at on the TV, as a gain (1%). Its volume says nothing there: its stream
/// stays at full level and the TV's own volume is apart from Spotify's. Little, as
/// a volume sent to Soloist a moment after it lost playback sets the device that took it.
const SOLOIST_GAIN: f32 = 0.000_001;
/// The volume this device has on the account's device list until one of Spotify's apps moves it,
/// where the TV's own volume is the one heard.
const LISTED_VOLUME: f32 = 0.5;
/// How much further up the UI's slider takes the TV's volume in one go: a click of the pointer at its
/// far end would be the TV at full. It stops at `Settings::slider_max`; the remote
/// goes past both.
const SLIDER_LEAP: f32 = 0.1;
/// How often it is looked at whether Soloist's cached songs can be brought back to their limit, which
/// it goes past by itself (`keep_cache_small`).
const TRIM_LOOK: Duration = Duration::from_secs(30);
/// How long nothing has to have played on the TV for that. It is done at the end in any case.
const TRIM_QUIET: Duration = Duration::from_secs(5 * 60);
/// Past how many megabytes it is done while the TV plays too: the partition has 1.5 GB for them.
const TRIM_FULL_MB: u64 = 1024;
/// How long Soloist may be off the device list before this device lists itself again.
const SOLOIST_GONE: Duration = Duration::from_secs(15);
/// The name on the account's Spotify Connect device list, unless SONORAD_NAME says otherwise.
/// Soloist goes by it too (`soloist/run.sh` renames it), as the device that plays.
const DEVICE_NAME: &str = "LG webOS TV (Mareea)";

/// How long a track list the UI was shown is kept: to play from it, and to answer the next look at
/// it at once while it is read again.
const LIST_KEEP: Duration = Duration::from_secs(60 * 60);
/// How many track lists are kept at most.
const LISTS: usize = 16;
/// A kept list read or checked this recently is answered without reading it again.
const LIST_FRESH: Duration = Duration::from_secs(30);
/// How many of the library's playlists are read at start, so the first look at them is instant.
const WARM_PLAYLISTS: usize = 6;
/// The album covers of a mosaic, for a playlist without a picture of its own.
const MOSAIC: usize = 4;
/// How old the kept home feed may be before a look at it reads it again in the background.
const HOME_FRESH: Duration = Duration::from_secs(10 * 60);
/// How old the kept genre list may be before a look at it reads it again in the background.
const GENRES_FRESH: Duration = Duration::from_secs(6 * 60 * 60);
/// How long a genre's page is answered from what was read.
const GENRE_FRESH: Duration = Duration::from_secs(10 * 60);
/// How many genre pages are kept; the oldest read goes first.
const GENRES_KEPT: usize = 12;
/// How many lyrics sheets are kept; the oldest goes first.
const LYRICS_KEPT: usize = 50;
/// How long the first look at the home feed waits for this run's read before it takes the one the
/// last run stashed: Home changes every day, so the stashed one is only for a slow or failed read.
const HOME_WAIT: Duration = Duration::from_millis(1500);
/// How often a running sonorad stashes what it read, when that changed (`stash_now`), so a TV
/// switched off with the app open loses little.
const STASH_EVERY: Duration = Duration::from_secs(5 * 60);
/// How long the end waits for the last stash to be written, beside `QUIT_FLUSH`.
const STASH_WAIT: Duration = Duration::from_secs(3);
/// Mareea, the TV app, which carries sonorad and starts it (`bin/start.sh`).
const APP: &str = "com.lucariki.mareea";
/// What is in front instead of Mareea without the app having been left.
const SCREEN_SAVER_APP: &str = "com.webos.app.screensaver";
/// How long the app may be off the screen before the music stops and sonorad ends: long enough
/// for the application manager to name what came in front.
const LEAVE_GRACE: Duration = Duration::from_secs(2);
/// How often it is looked at again while the screen saver is over the app.
const COVERED_LOOK: Duration = Duration::from_secs(5);
/// How long a starting sonorad waits for the app's page to connect, and how long it goes on once
/// none is connected (the app crashed, or was closed without a word), before it ends.
const FIRST_CONNECT: Duration = Duration::from_secs(60);
const ALONE_AFTER: Duration = Duration::from_secs(20);
const ALONE_LOOK: Duration = Duration::from_secs(5);
/// How long the pause and the leave from the device list get to go out before sonorad ends.
const QUIT_FLUSH: Duration = Duration::from_millis(1200);
/// What sonorad ends with to be started again at once (`bin/start.sh`).
const RESTART: i32 = 3;
/// How long trimming Soloist's cached songs may hold up the end.
const QUIT_TRIM: Duration = Duration::from_secs(5);
/// The songs at the top of an artist page.
const ARTIST_TOP: usize = 5;
/// How many songs the catalogue is told an artist page already ranks: as many as it ranks itself,
/// so it reads no releases for more.
const ARTIST_KNOWN: usize = 30;
/// How long after a play started here the device list may still say another device plays:
/// Spotify takes a moment to move playback, and a report from before would show the phone's song
/// again.
const LOCAL_GRACE: Duration = Duration::from_secs(4);
/// How often it is checked whether the TV slept, and by how much the wall clock has to be ahead of the
/// monotonic one, which stands still meanwhile, for that. Longer than what has the dealer connect again
/// (`SUSPENDED` in librespot-core), which brings what plays now.
const WAKE_LOOK: Duration = Duration::from_secs(2);
const ASLEEP: Duration = Duration::from_secs(60);
/// How many songs in a row that cannot be played stop the queue (with no network every one of them
/// fails at once), and how long each waits before the next is tried. As in Sonora.
const FAILURE_LIMIT: usize = 3;
const FAILURE_WAIT: Duration = Duration::from_secs(1);
/// How long the song another device plays may take to read. The Spotify Connect loop waits on it.
const REMOTE_READ: Duration = Duration::from_secs(3);
/// How long after a start sent to Soloist the same start coming back is its refusal.
const SENT_START: Duration = Duration::from_secs(10);
/// How long after a play from the TV its shuffle and repeat hold against the ones Soloist last
/// played with, which it reports as it starts.
const ASSERT: Duration = Duration::from_secs(4);
/// How many songs to come Soloist is given (`hand_on`).
const HANDED_ON: usize = 50;
/// How long after a change they go to it, and after each try whether it has them is looked at.
const HAND_ON_AFTER: [Duration; 3] = [
    Duration::from_millis(1200),
    Duration::from_millis(1500),
    Duration::from_secs(3),
];
/// How many songs' radios are remembered as the playlists they are.
const RADIOS: usize = 200;
/// How many songs read on their own (another device's queue) are kept; past that all go.
const SONGS_KEPT: usize = 500;
/// How long after Spotify says a playlist or the library changed it is read again: an edit of
/// several songs is said once for each.
const CHANGE_SETTLE: Duration = Duration::from_secs(1);
/// How long playback asked for from another device may take to come before that is said to have failed.
const MOVE_PATIENCE: Duration = Duration::from_secs(8);
/// How long after a Jam is started here the end of the one before may still be told.
const JAM_OVERLAP: Duration = Duration::from_secs(4);
/// How long after the song the sleep timer waits for should have ended it is looked at again.
const SONG_OVER: Duration = Duration::from_secs(5);
/// How near its start a song that was further in has to be to have started over.
const REPEATED: Duration = Duration::from_secs(10);
/// The longest sleep timer, in minutes.
const SLEEP_MAX: u64 = 12 * 60;
/// How many megabytes of Soloist's songs stay when they are cleared: the one that plays, and the next.
const CACHE_LEFT_MB: u64 = 64;
/// How many songs of the queue the UI lists.
const QUEUE_SHOWN: usize = 60;
/// With how many tracks left after the current one autoplay adds more (`top_up`). Late, so a
/// queue shows its own songs until near its end; one ahead, so a skip does not outrun the read.
const AUTOPLAY_AHEAD: usize = 1;
/// How long after a song of a list only Spotify knows was loaded Soloist may take to list the rest.
const FOREIGN_SETTLE: Duration = Duration::from_secs(5);
/// How many of another device's upcoming songs the queue panel lists.
const REMOTE_QUEUE: usize = 40;
/// The waits before a Spotify Connect start that failed is tried again. Right after a restart or
/// a wake from standby the network can be gone a while (2026-12-01: resets for ~40 s).
const START_RETRIES: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];

fn ms(duration: Duration) -> u64 {
    duration.as_millis() as u64
}

// ---------- DTOs ----------

#[derive(Clone, Debug, Serialize)]
struct TrackDto {
    id: String,
    name: String,
    artists: String,
    album: String,
    album_id: Option<String>,
    cover: Option<String>,
    duration_ms: u64,
    explicit: bool,
    /// When it was liked, in seconds since the epoch (Liked Songs only).
    #[serde(skip_serializing_if = "Option::is_none")]
    added_at: Option<i64>,
}

fn dto(track: &Track) -> TrackDto {
    TrackDto {
        id: track.id.clone().unwrap_or_default(),
        name: track.name.clone(),
        artists: track.artists.clone(),
        album: track.album.clone(),
        album_id: track.album_id.clone(),
        cover: track.cover.clone(),
        duration_ms: ms(track.duration),
        explicit: track.explicit,
        added_at: track.added_at,
    }
}

/// The tracks that can be played, in order.
fn playable(list: Vec<Track>) -> Vec<Track> {
    list.into_iter()
        .filter(|track| track.playable && track.id.is_some())
        .collect()
}

/// Liked Songs the way Spotify lists them: the most recently added first, undated ones last.
/// Every place that lists or plays them goes through this, so queue indexes match the list.
async fn liked_newest_first(api: &dyn MusicApi) -> Result<Vec<Track>> {
    Ok(newest_first(api.saved_tracks().await?))
}

/// Liked Songs in the order `liked_newest_first` lists them.
fn newest_first(mut list: Vec<Track>) -> Vec<Track> {
    list.sort_by_key(|track| std::cmp::Reverse(track.added_at.unwrap_or(i64::MIN)));
    list
}

/// The library as the UI gets it, to tell whether a read changed anything.
fn shelf_json(list: &[PlaylistDto]) -> String {
    serde_json::to_string(list).unwrap_or_default()
}

/// Whether two reads of a list hold the same songs in the same order, added at the same times.
fn same_tracks(a: &[Track], b: &[Track]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.id == y.id && x.added_at == y.added_at)
}

/// Where a collection's list is kept: `kind:id`, the query standing in for the id of a search.
fn list_key(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

#[derive(Clone, Serialize, Deserialize)]
struct PlaylistDto {
    id: String,
    name: String,
    owner: String,
    cover: Option<String>,
    track_count: u32,
    /// Album covers for a playlist without a picture of its own, drawn as a 2x2 mosaic.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    covers: Vec<String>,
    /// Whether the listener can add songs to it (theirs or collaborative).
    editable: bool,
    /// Whether `owner` is a name: Spotify now and then answers only the account id. The UI gets it
    /// too, so the stash keeps it.
    #[serde(default)]
    named: bool,
}

fn playlist(p: &Playlist) -> PlaylistDto {
    PlaylistDto {
        id: p.id.clone(),
        name: p.name.clone(),
        owner: p.owner.clone(),
        cover: p.cover.clone(),
        track_count: p.track_count,
        covers: Vec::new(),
        editable: p.takes_tracks(),
        named: p.owner_id.is_empty() || p.owner != p.owner_id,
    }
}

/// What an `ItemDto` is, as a name: an alias, so serde does not take the field for text borrowed
/// from what it reads (it goes by the spelling `&str`), and `item_kind` reads it back.
type ItemKind = &'static str;

#[derive(Clone, Serialize, Deserialize)]
struct ItemDto {
    #[serde(deserialize_with = "item_kind")]
    kind: ItemKind,
    id: String,
    name: String,
    subtitle: String,
    cover: Option<String>,
}

fn item(entry: &GenreItem) -> Option<ItemDto> {
    Some(match entry {
        GenreItem::Playlist(p) => ItemDto {
            kind: "playlist",
            id: p.id.clone(),
            name: p.name.clone(),
            subtitle: p.owner.clone(),
            cover: p.cover.clone(),
        },
        GenreItem::Album(a) => ItemDto {
            kind: "album",
            id: a.id.clone(),
            name: a.name.clone(),
            subtitle: a.artists.clone(),
            cover: a.cover.clone(),
        },
        GenreItem::Artist(a) => ItemDto {
            kind: "artist",
            id: a.id.clone(),
            name: a.name.clone(),
            subtitle: "Artist".to_owned(),
            cover: a.cover.clone(),
        },
        GenreItem::Track(t) => ItemDto {
            kind: "track",
            id: t.id.clone()?,
            name: t.name.clone(),
            subtitle: t.artists.clone(),
            cover: t.cover.clone(),
        },
        GenreItem::Genre(g) => ItemDto {
            kind: "genre",
            id: g.id.clone(),
            name: g.name.clone(),
            subtitle: String::new(),
            cover: g.cover.clone(),
        },
    })
}

/// An `ItemDto::kind` read back from the stash, as one of the kinds `item` names.
fn item_kind<'de, D: serde::Deserializer<'de>>(from: D) -> Result<ItemKind, D::Error> {
    let kind = String::deserialize(from)?;
    ["playlist", "album", "artist", "track", "genre"]
        .into_iter()
        .find(|known| *known == kind)
        .ok_or_else(|| serde::de::Error::custom(format!("no card is a {kind}")))
}

#[derive(Clone, Serialize, Deserialize)]
struct SectionDto {
    title: String,
    items: Vec<ItemDto>,
}

/// A genre's page: its name and its rows, drawn like Home's.
#[derive(Serialize)]
struct GenreDto {
    name: String,
    sections: Vec<SectionDto>,
}

/// Browse rows as the UI draws them, without the empty ones and the cards it cannot open.
fn sections(list: &[GenreSection]) -> Vec<SectionDto> {
    list.iter()
        .map(|section| SectionDto {
            title: section.title.clone(),
            items: section.items.iter().filter_map(item).collect(),
        })
        .filter(|section| !section.items.is_empty())
        .collect()
}

#[derive(Serialize)]
struct SearchDto {
    tracks: Vec<TrackDto>,
    albums: Vec<Album>,
    playlists: Vec<PlaylistDto>,
    artists: Vec<SavedArtist>,
}

#[derive(Serialize)]
struct ArtistDto {
    /// The most played songs, the first of `play?kind=artist`.
    top: Vec<TrackDto>,
    albums: Vec<AlbumDto>,
    /// How many songs playing the artist queues.
    count: usize,
    listeners: Option<u64>,
    bio: Option<String>,
}

#[derive(Serialize)]
struct AlbumDto {
    id: String,
    name: String,
    /// album | ep
    kind: &'static str,
    year: i32,
    cover: Option<String>,
}

/// A saved album or a followed artist, for the Library.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SavedDto {
    id: String,
    name: String,
    /// Who made the album; empty for an artist.
    artists: String,
    cover: Option<String>,
}

/// What the Library keeps besides the playlists.
#[derive(Clone, Copy)]
enum Saves {
    Albums,
    Artists,
}

impl Saves {
    /// Where the UI asks for them, and what it is told when they changed.
    fn path(self) -> &'static str {
        match self {
            Self::Albums => "albums",
            Self::Artists => "artists",
        }
    }
}

fn album_dto(album: &Album) -> AlbumDto {
    AlbumDto {
        id: album.id.clone(),
        name: album.name.clone(),
        kind: match album.release_type {
            ReleaseType::Ep => "ep",
            _ => "album",
        },
        year: album.year,
        cover: album.cover.clone(),
    }
}

/// The artist's own albums and EPs, the most popular first: the ones on `popular`, Spotify's own list,
/// in its order, then the rest by weight, and a box set only after the album it is of
/// (`albums_before_box_sets`). An album weighs as its three most popular songs on
/// `songs` (the artist's list, each song once), the first counting most. Releases none of those
/// songs come from, such as a later edition of an album, go last, newest first. An artist with no
/// albums or EPs gets their singles instead.
pub fn popular_albums(releases: Vec<Album>, popular: &[Album], songs: &[Track]) -> Vec<Album> {
    let mut found: HashMap<&str, Vec<u32>> = HashMap::new();
    for song in songs {
        if let Some(album) = song.album_id.as_deref() {
            found.entry(album).or_default().push(song.popularity);
        }
    }
    let weight = |album: &Album| -> u32 {
        let Some(found) = found.get(album.id.as_str()) else {
            return 0;
        };
        let mut found = found.clone();
        found.sort_unstable_by(|a, b| b.cmp(a));
        found.iter().zip([4, 2, 1]).map(|(p, w)| p * w).sum()
    };
    let own = |album: &Album| matches!(album.release_type, ReleaseType::Album | ReleaseType::Ep);
    let mut albums: Vec<Album> = match releases.iter().any(own) {
        true => releases.into_iter().filter(own).collect(),
        false => releases
            .into_iter()
            .filter(|album| album.release_type == ReleaseType::Single)
            .collect(),
    };
    // the releases come newest first and the sort is stable, so ties stay newest first
    albums.sort_by_cached_key(|album| {
        let listed = popular.iter().position(|known| known.id == album.id);
        (
            listed.unwrap_or(usize::MAX),
            std::cmp::Reverse(weight(album)),
        )
    });
    albums_before_box_sets(&mut albums);
    albums
}

/// Puts the plain edition of an album in the place of a box set of it that comes first, and the box
/// set right after. Spotify credits Metallica's best known songs to "Metallica (Remastered Deluxe
/// Box Set)" and lists that one first itself, where a listener looks for the album.
fn albums_before_box_sets(albums: &mut Vec<Album>) {
    let boxed = |album: &Album| album.name.to_lowercase().contains("box set");
    let title = |album: &Album| {
        let name = album.name.to_lowercase();
        let end = name.find(['(', '[']).unwrap_or(name.len());
        name[..end].trim().to_owned()
    };
    let live = |album: &Album| {
        let name = album.name.to_lowercase();
        name.split(|c: char| !c.is_alphanumeric())
            .any(|word| word == "live")
    };
    for at in 0..albums.len() {
        if !boxed(&albums[at]) {
            continue;
        }
        let of = title(&albums[at]);
        let same = |album: &Album| !boxed(album) && !live(album) && title(album) == of;
        if of.is_empty() || albums[..at].iter().any(same) {
            continue;
        }
        if let Some(plain) = albums[at..].iter().position(same) {
            let album = albums.remove(at + plain);
            albums.insert(at, album);
        }
    }
}

#[derive(Serialize)]
struct MeDto {
    id: String,
    name: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct WordDto {
    s: u64,
    e: u64,
    t: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct LaneDto {
    s: u64,
    e: Option<u64>,
    t: String,
    w: Option<Vec<WordDto>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct LineDto {
    s: u64,
    e: Option<u64>,
    t: String,
    w: Option<Vec<WordDto>>,
    /// Background vocals sung with this line.
    bg: Vec<LaneDto>,
    /// A second singer, shown on the other side.
    counter: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct LyricsDto {
    id: String,
    source: Option<String>,
    /// The service a sheet came through when its terms ask to be named (lrc.red).
    credit: Option<String>,
    /// The song's writers, when the sheet names them.
    writers: Vec<String>,
    synced: bool,
    lines: Vec<LineDto>,
    plain: Option<String>,
    /// Nothing was found, but a source did not answer: worth asking again.
    again: bool,
}

fn words(list: &Option<Vec<LyricsWord>>) -> Option<Vec<WordDto>> {
    list.as_ref().map(|words| {
        words
            .iter()
            .map(|w| WordDto {
                s: ms(w.start),
                e: ms(w.end),
                t: w.text.clone(),
            })
            .collect()
    })
}

fn line(l: &LyricsLine) -> LineDto {
    LineDto {
        s: ms(l.start),
        e: l.end.map(ms),
        t: l.text.clone(),
        w: words(&l.words),
        bg: l
            .secondary
            .iter()
            .map(|lane| LaneDto {
                s: ms(lane.start),
                e: lane.end.map(ms),
                t: lane.text.clone(),
                w: words(&lane.words),
            })
            .collect(),
        counter: !l.voice.lead(),
    }
}

fn lyrics_dto(id: &str, hit: Option<&LyricsHit>) -> LyricsDto {
    let mut out = LyricsDto {
        id: id.to_owned(),
        source: None,
        credit: None,
        writers: Vec::new(),
        synced: false,
        lines: Vec::new(),
        plain: None,
        again: false,
    };
    let Some(hit) = hit else {
        return out;
    };
    out.source = Some(hit.source.to_owned());
    out.credit = lyrics::credit(hit.source).map(|c| c.name.to_owned());
    out.writers = hit.writers.clone();
    match &hit.lyrics {
        Lyrics::Synced { lines } => {
            out.synced = true;
            out.lines = lines.iter().map(line).collect();
        }
        Lyrics::Plain { text, .. } => {
            out.plain = (!text.trim().is_empty()).then(|| text.clone());
        }
    }
    out
}

// ---------- player state ----------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Repeat {
    Off,
    All,
    One,
}

impl Repeat {
    fn remote(self) -> RemoteRepeat {
        match self {
            Repeat::Off => RemoteRepeat::Off,
            Repeat::All => RemoteRepeat::All,
            Repeat::One => RemoteRepeat::One,
        }
    }

    fn from_remote(repeat: RemoteRepeat) -> Self {
        match repeat {
            RemoteRepeat::Off => Repeat::Off,
            RemoteRepeat::All => Repeat::All,
            RemoteRepeat::One => Repeat::One,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
struct Status {
    /// idle | loading | playing | paused
    state: &'static str,
    track: Option<TrackDto>,
    position_ms: u64,
    duration_ms: u64,
    index: usize,
    queue_len: usize,
    volume: f32,
    /// One D-pad step of the volume slider: a unit of the TV's own volume, or a tenth of the gain.
    volume_step: f32,
    shuffle: bool,
    /// off | all | one
    repeat: &'static str,
    liked: bool,
    /// What plays after this track as the repeat mode stands, for the UI's "Up next" card.
    next: Option<TrackDto>,
    /// Stands for the songs that come next in their order: another number is a queue to read again.
    order: u32,
    /// The Spotify Jam the account is in, host first, for the player's corner.
    jam: Option<Vec<JamMemberDto>>,
    /// The link that invites to it, when the account is its host: the Jam sheet shows it as a code.
    jam_link: Option<String>,
    /// The sleep timer, while one is set.
    sleep: Option<SleepDto>,
    /// Which change this is: every publish counts one up, from the start time in ms, so a UI can
    /// drop a status older than one it drew (a POST's answer coming in after the socket's news).
    seq: u64,
    /// Set while another of the account's devices (a phone) plays: the rest of the status is then
    /// that device's playback, which the transport endpoints steer.
    remote: Option<RemoteDto>,
}

#[derive(Clone, Debug, Serialize)]
struct SleepDto {
    /// How long until the timer is up; 0 once it waits for the end of the song.
    left_ms: u64,
}

/// The sleep timer: once it is up the song that plays is the last one, and at
/// its end the music stops and the TV is turned off (`fall_asleep`). Night mode has no part in it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sleep {
    /// Waits for this time.
    At(Instant),
    /// Waits for the end of the song, which has been this far in: Soloist repeats a song by itself,
    /// without saying that it ended.
    Song(Duration),
}

#[derive(Clone, Debug, Serialize)]
struct RemoteDto {
    /// The device's name on the account's device list.
    device: String,
    /// phone | computer | tablet | speaker | tv | console | car | other
    kind: &'static str,
}

/// Playback on another of the account's devices, shown here as if it played here and steered from
/// here: the TV shows what the phone plays, and its controls steer the phone.
struct Remote {
    device: Device,
    state: Arc<Snapshot>,
    /// When it was last reported.
    heard: SystemTime,
    /// The song playing there and the one after it, as read from Spotify.
    track: Option<Track>,
    next: Option<Track>,
    liked: bool,
}

impl Remote {
    fn track_id(&self) -> Option<&str> {
        self.track.as_ref().and_then(|t| t.id.as_deref())
    }

    /// Writes this playback over `status`. A song that could not be read leaves the status as it
    /// was, since there would be nothing to draw.
    fn show(&self, status: &mut Status) {
        let Some(track) = &self.track else {
            return;
        };
        let state = &self.state;
        status.state = match state.playing {
            true => "playing",
            false => "paused",
        };
        status.track = Some(dto(track));
        status.position_ms = ms(state.live_position());
        status.duration_ms = match state.duration.is_zero() {
            true => ms(track.duration),
            false => ms(state.duration),
        };
        status.index = state.index.unwrap_or(0);
        status.queue_len = state.upcoming.len() + 1;
        status.shuffle = state.shuffle.unwrap_or(false);
        status.repeat = Repeat::from_remote(state.repeat.unwrap_or_default()).as_str();
        status.liked = self.liked;
        status.next = self.next.as_ref().map(dto);
        status.remote = Some(RemoteDto {
            device: self.device.name.clone(),
            kind: kind_name(self.device.kind),
        });
    }
}

#[derive(Clone, Debug, Serialize)]
struct JamMemberDto {
    /// Stable across updates, so the UI can tell who joined or left.
    id: String,
    name: String,
    image: Option<String>,
    host: bool,
    you: bool,
}

/// The people in a Jam, the host first, then in Spotify's order.
fn jam_members(jam: &Jam) -> Vec<JamMemberDto> {
    let mut members: Vec<JamMemberDto> = jam
        .members
        .iter()
        .map(|m| JamMemberDto {
            id: m.id.clone(),
            name: if m.name.is_empty() {
                m.username.clone()
            } else {
                m.name.clone()
            },
            image: m.image.clone(),
            host: m.host,
            you: m.you,
        })
        .collect();
    members.sort_by_key(|m| !m.host);
    members
}

/// The songs in a row that could not be played, until one can.
#[derive(Clone, Default)]
struct Failures {
    count: usize,
    /// The first of them, which Play tries again once the queue stopped.
    first: Option<String>,
}

/// The session Spotify has the account in. It opens one with nobody but the host by itself, and
/// another the moment one is ended (2026-12-03), so it only counts as a Jam once somebody else is in
/// it or it was started here.
#[derive(Default)]
struct JamSeen {
    link: Option<String>,
    /// When it was started here, until it ends.
    started: Option<Instant>,
}

struct Inner {
    /// The queue in play order.
    queue: Vec<Track>,
    /// The queue as it was started, to come back to when shuffle is turned off.
    original: Vec<Track>,
    index: usize,
    /// How many of the tracks right after `index` were queued by hand, so the next one queued goes
    /// after them and before the rest of the list, as Spotify's queue does.
    queued: usize,
    /// How many tracks at the end of the queue, and of `original`, autoplay put there (`top_up`).
    radio: usize,
    /// The tracks queued by hand that the collection does not hold (`within`).
    extra: HashSet<String>,
    /// Whether Soloist took the songs it was given (`hand_on`), and orders them from then on.
    handed: bool,
    /// The tracks on Soloist's own queue, as it last listed them (`follow_listing`): queued from
    /// one of Spotify's apps, or put there near the end of the one before.
    theirs: HashSet<String>,
    shuffle: bool,
    repeat: Repeat,
    /// The collection the queue was started from, as Spotify Connect names it.
    context: Option<Collection>,
    /// The list Soloist plays in, by its uri, when only Spotify knows what is in it (an artist's songs
    /// started on a phone): the queue is then what Soloist lists, and grows with it.
    foreign: Option<String>,
    /// When a track was last loaded.
    loaded: Instant,
    /// Whether this device holds playback on the account, so its state is reported.
    claimed: bool,
    /// The volume Spotify's apps show for this device, where it is not the one heard (the TV's own).
    listed_volume: Option<f32>,
    sleep: Option<Sleep>,
    jam: JamSeen,
    failures: Failures,
    /// Whether the player has nothing of the current song, as it could not be played: Play loads it.
    unloaded: bool,
    /// Counts the loads, so the wait after a failed song gives way to a later one.
    loads: u64,
    status: Status,
    /// Another device's playback, shown instead of this one's while it lasts.
    remote: Option<Remote>,
    /// When a play was last started here, so a device list from before it is not shown.
    local_at: Option<Instant>,
}

/// A track list the UI was shown and when it was last read, or a read of it started.
type Kept = (Instant, Arc<Vec<Track>>);
/// The library's playlists and when they were last read, or a read of them started.
type Shelf = (Instant, Arc<Vec<PlaylistDto>>);
/// What is saved of one kind and when it was last read, or a read of it started.
type Saved = (Instant, Arc<Vec<SavedDto>>);
/// The home feed and when it was last read, or a read of it started.
type Feed = (Instant, Arc<Vec<SectionDto>>);
/// The genre list and when it was last read, or a read of it started.
type Genres = (Instant, Arc<Vec<ItemDto>>);
/// A genre's page and when it was read.
type GenrePage = (Instant, Arc<GenreDto>);
/// A lyrics sheet and when it was found.
type Sheet = (Instant, Arc<LyricsDto>);

/// What a run stashes on disk for the next (`crate::stash`): what it read from Spotify, as the UI
/// gets it, so the next run answers at once and reads it again behind (`App::unstash`). Lists of
/// searches, radios and single songs are left out.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stash {
    home: Option<Arc<Vec<SectionDto>>>,
    genres: Option<Arc<Vec<ItemDto>>>,
    library: Option<Arc<Vec<PlaylistDto>>>,
    albums: Option<Arc<Vec<SavedDto>>>,
    artists: Option<Arc<Vec<SavedDto>>>,
    /// Track lists by `list_key`, the latest read first.
    lists: Vec<(String, Arc<Vec<Track>>)>,
    /// Lyrics sheets, the latest first.
    lyrics: Vec<Arc<LyricsDto>>,
}

/// Starts reading the last run's stash beside Spotify's sign-in, for `run` to take.
pub fn read_stash() -> std::thread::JoinHandle<Option<crate::stash::Found<Stash>>> {
    std::thread::spawn(crate::stash::read::<Stash>)
}

/// Whether the list kept under `key` stays however old it gets and whatever else is read: Liked
/// Songs, the longest and the most opened. Walking Home had the UI read ahead the lists of the cards
/// it passed (`prefetch` in app.js), which pushed it out of `LISTS`, and opening it then waited
/// 1-1.5 s for Spotify (trace on the TV, 2026-12-16). A page still has it read again behind.
fn lasting(key: &str) -> bool {
    key == "liked:"
}

/// Whether the list kept under `key` goes in the stash: a collection's, not a search's, a radio's
/// or a single song's.
fn stashable(key: &str) -> bool {
    ["liked:", "playlist:", "album:", "artist:"]
        .iter()
        .any(|kind| key.starts_with(kind))
}

/// What Soloist said comes after `track`: the songs queued by hand, then the rest.
#[derive(Clone)]
struct Listed {
    track: String,
    queued: Vec<String>,
    upcoming: Vec<String>,
}

struct App {
    me: MeDto,
    api: Arc<dyn MusicApi>,
    player: Box<dyn Player>,
    inner: Mutex<Inner>,
    saved: Mutex<HashSet<String>>,
    lyric_sources: Vec<Arc<dyn LyricsProvider>>,
    lyrics_cache: Mutex<HashMap<String, Sheet>>,
    /// Track lists the UI was shown, by `list_key`, so playing from one starts at once and with
    /// the indexes the UI drew.
    lists: Mutex<HashMap<String, Kept>>,
    /// The lists the last run stashed, by `list_key`: a page gets one at once while it is read
    /// again (`page_list`); playing never starts from one.
    stashed_lists: Mutex<HashMap<String, Arc<Vec<Track>>>>,
    /// The home feed the last run stashed, for a first look whose read is slow or fails (`home`).
    stashed_home: Mutex<Option<Arc<Vec<SectionDto>>>>,
    /// Held while a stash is written, so two writes never meet (`stash_now`).
    stashing: Mutex<()>,
    /// The library's playlists, answered at once and read again in the background.
    library: Mutex<Option<Shelf>>,
    /// The library's saved albums and followed artists, kept like the playlists.
    albums: Mutex<Option<Saved>>,
    artists: Mutex<Option<Saved>>,
    /// Whether mosaics are being drawn, so only one round runs at a time.
    mosaics: AtomicBool,
    /// The home feed, answered at once and read again in the background now and then.
    home: Mutex<Option<Feed>>,
    /// Spotify's browse categories, kept like the home feed.
    genres: Mutex<Option<Genres>>,
    /// Genre pages lately opened, by genre id.
    genre_pages: Mutex<HashMap<String, GenrePage>>,
    /// Held while the home feed or the genres are read from Spotify, so a look that comes meanwhile
    /// (the UI's first one, while the read-ahead reads) takes that read's answer instead of a second.
    home_reading: tokio::sync::Mutex<()>,
    genres_reading: tokio::sync::Mutex<()>,
    /// Counts Mareea's comings and goings, so a close waits for the latest one.
    ui_turn: AtomicU64,
    /// Whether Mareea is off the TV's screen, or closed.
    ui_away: AtomicBool,
    /// Whether the screen saver is what it is off the screen for.
    ui_covered: AtomicBool,
    /// Set once sonorad is on its way out (`quit`).
    quitting: AtomicBool,
    /// Counts Spotify Connect starts, so a start tried again gives way to a later one.
    start_turn: AtomicU64,
    /// The playlists Spotify keeps the radios read here as, by the song's id.
    radios: Mutex<HashMap<String, String>>,
    /// Songs read on their own, by id (`resolve`).
    songs: Mutex<HashMap<String, Track>>,
    /// Set once Spotify says the library changed, with the playlists in it that did, by id, until
    /// they are read again, and told when it is (`keep_up`).
    edited: Mutex<Option<HashSet<String>>>,
    editing: Notify,
    /// What Soloist last listed next, and told when that or the queue changed (`hand_on`).
    listed: Mutex<Option<Listed>>,
    handing: Notify,
    /// The track last started on Soloist inside its collection, and when (`start_on_soloist`).
    sent_start: Mutex<Option<(String, Instant)>>,
    /// When a play was last started from this device's own UI (`follow_order`).
    started_at: Mutex<Option<Instant>>,
    /// Told whenever what comes next changes, for autoplay to look at what is left (`top_up`).
    moved: Notify,
    link: Option<Arc<Connect>>,
    /// The TV's own volume, which the UI moves when it is there. Spotify's apps never do.
    tv_volume: Option<TvVolume>,
    /// What this device and Soloist are called on the account's device list.
    device_name: String,
    /// The setup or the removal of the lossless add-on, when one is under way.
    lossless: Arc<Lossless>,
    /// The account's other Spotify Connect devices as last listed (Soloist among them).
    roster_devices: Mutex<Vec<Device>>,
    /// The last state told to Spotify Connect.
    sent: Mutex<Option<Arc<Snapshot>>>,
    tx: broadcast::Sender<String>,
    settings: Mutex<Settings>,
    /// What the network has to bring to get in, for the About page.
    token: Option<String>,
    /// When sonorad was started.
    born: Instant,
    /// The number of the last status published (see `Status::seq`).
    seq: AtomicU64,
    /// Whether Spotify's Soloist plays here (set up with `sonorad soloist`). It is a Spotify
    /// Connect device of its own and reports what it plays, so this device then never does,
    /// and the release Soloist's start brings is not a reason to pause.
    soloist: bool,
}

/// What `slot` keeps, if anything, and whether it is to be read again, as it was not for `fresh`. It is
/// marked as read now then, so a second look meanwhile does not have it read again too.
fn look<T>(slot: &Mutex<Option<(Instant, Arc<T>)>>, fresh: Duration) -> Option<(Arc<T>, bool)> {
    let mut slot = locked(slot);
    let (at, kept) = slot.as_mut()?;
    let again = at.elapsed() >= fresh;
    if again {
        *at = Instant::now();
    }
    Some((kept.clone(), again))
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    /// With nothing queued and nothing read yet. `soloist`: whether Spotify's Soloist plays here.
    fn new(
        me: MeDto,
        api: Arc<dyn MusicApi>,
        player: Box<dyn Player>,
        tv_volume: Option<TvVolume>,
        token: Option<String>,
        settings: Settings,
        soloist: bool,
    ) -> Self {
        Self {
            me,
            link: api.connect(),
            api,
            player,
            inner: Mutex::new(Inner {
                queue: Vec::new(),
                original: Vec::new(),
                index: 0,
                queued: 0,
                radio: 0,
                extra: HashSet::new(),
                handed: false,
                theirs: HashSet::new(),
                shuffle: false,
                repeat: Repeat::Off,
                context: None,
                foreign: None,
                loaded: Instant::now(),
                claimed: false,
                listed_volume: tv_volume.is_some().then_some(LISTED_VOLUME),
                sleep: None,
                jam: JamSeen::default(),
                failures: Failures::default(),
                unloaded: false,
                loads: 0,
                status: Status {
                    state: "idle",
                    // the TV says its own in a moment; until then nothing may be counted from a full one
                    volume: if tv_volume.is_some() { 0.0 } else { 1.0 },
                    volume_step: if tv_volume.is_some() { 0.01 } else { 0.1 },
                    repeat: Repeat::Off.as_str(),
                    ..Status::default()
                },
                remote: None,
                local_at: None,
            }),
            saved: Mutex::new(HashSet::new()),
            lyric_sources: lyric_sources(),
            lyrics_cache: Mutex::new(HashMap::new()),
            lists: Mutex::new(HashMap::new()),
            stashed_lists: Mutex::new(HashMap::new()),
            stashed_home: Mutex::new(None),
            stashing: Mutex::new(()),
            library: Mutex::new(None),
            albums: Mutex::new(None),
            artists: Mutex::new(None),
            mosaics: AtomicBool::new(false),
            home: Mutex::new(None),
            genres: Mutex::new(None),
            genre_pages: Mutex::new(HashMap::new()),
            home_reading: tokio::sync::Mutex::new(()),
            genres_reading: tokio::sync::Mutex::new(()),
            ui_turn: AtomicU64::new(0),
            ui_away: AtomicBool::new(true),
            ui_covered: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
            start_turn: AtomicU64::new(0),
            radios: Mutex::new(HashMap::new()),
            songs: Mutex::new(HashMap::new()),
            edited: Mutex::new(None),
            editing: Notify::new(),
            listed: Mutex::new(None),
            handing: Notify::new(),
            sent_start: Mutex::new(None),
            started_at: Mutex::new(None),
            moved: Notify::new(),
            tv_volume,
            device_name: device_name(),
            lossless: Arc::default(),
            roster_devices: Mutex::new(Vec::new()),
            sent: Mutex::new(None),
            tx: broadcast::channel(64).0,
            settings: Mutex::new(settings),
            token,
            born: Instant::now(),
            seq: AtomicU64::new(
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .map_or(0, |since| since.as_millis() as u64),
            ),
            soloist,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        locked(&self.inner)
    }

    fn publish(&self, inner: &Inner) {
        let mut status = view(inner);
        status.seq = self.seq.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(json) = serde_json::to_string(&status) {
            let _ = self.tx.send(json);
        }
        self.report(inner);
    }

    /// Tells the account's other apps what plays here, while this device holds playback.
    fn report(&self, inner: &Inner) {
        let Some(link) = &self.link else {
            return;
        };
        let mut sent = locked(&self.sent);
        // with Soloist, it reports itself as the device that plays; reporting here too would
        // take playback from it and back again
        let now = match inner.claimed && !self.soloist {
            true => snapshot(inner),
            false => None,
        };
        match now {
            None => {
                if sent.take().is_some() {
                    link.send(Request::Publish(None));
                }
            }
            Some(now) => {
                let reason = sent
                    .as_ref()
                    .map_or(Some("first report"), |before| now.change(before));
                if let Some(reason) = reason {
                    log::debug!("connect: reporting because of the {reason}");
                    let now = Arc::new(now);
                    *sent = Some(now.clone());
                    link.send(Request::Publish(Some(now)));
                }
            }
        }
    }

    fn status(&self) -> Status {
        self.stamped(&self.lock())
    }

    /// The status as it stands, numbered as the last publish was.
    fn stamped(&self, inner: &Inner) -> Status {
        let mut status = view(inner);
        status.seq = self.seq.load(Ordering::Acquire);
        status
    }

    /// Sets the volume, 0..1: the TV's own when it can be set, else Sonora's software gain.
    fn set_volume(&self, level: f32) -> Status {
        let level = level.clamp(0.0, 1.0);
        match &self.tv_volume {
            Some(tv) if tv.adjustable() => tv.set(level),
            _ => self.player.set_gain(level),
        }
        let mut inner = self.lock();
        inner.status.volume = level;
        self.publish(&inner);
        self.stamped(&inner)
    }

    /// The account's other devices, kept for the debug endpoint (Soloist's id), and the playback
    /// on one of them, which the UI shows while it lasts. Soloist is named like this device, and
    /// its playback is the TV's own. A device starting to play, or playing another album or
    /// playlist, opens the full-screen player on a UI that is on screen.
    async fn on_roster(self: &Arc<Self>, roster: Roster) {
        *locked(&self.roster_devices) = roster.devices;
        let elsewhere = roster
            .elsewhere
            .filter(|elsewhere| elsewhere.device.name != self.device_name);
        let Some(elsewhere) = elsewhere else {
            let mut inner = self.lock();
            if let Some(gone) = inner.remote.take() {
                log::info!("connect: {} no longer plays", gone.device.name);
                self.publish(&inner);
            }
            return;
        };
        let recent = |inner: &Inner| inner.local_at.is_some_and(|at| at.elapsed() < LOCAL_GRACE);
        let (track, next) = {
            let inner = self.lock();
            if recent(&inner) {
                return log::debug!(
                    "connect: {} plays, as reported before the play here",
                    elsewhere.device.name
                );
            }
            // the songs read for the last report, by id
            let known = |id: Option<&str>| {
                let remote = inner.remote.as_ref()?;
                [remote.track.as_ref(), remote.next.as_ref()]
                    .into_iter()
                    .flatten()
                    .find(|t| t.id.is_some() && t.id.as_deref() == id)
                    .cloned()
            };
            let state = &elsewhere.state;
            let track_id = state.track.as_ref().map(|t| t.id.clone());
            let next_id = state.upcoming.first().map(|t| t.id.clone());
            (
                (track_id.clone(), known(track_id.as_deref())),
                (next_id.clone(), known(next_id.as_deref())),
            )
        };
        let track = match track {
            (_, Some(known)) => Some(known),
            (Some(id), None) => self.read_remote(&id).await,
            (None, None) => None,
        };
        let next = match next {
            (_, Some(known)) => Some(known),
            (Some(id), None) => self.read_remote(&id).await,
            (None, None) => None,
        };
        let mut inner = self.lock();
        if recent(&inner) {
            return; // a play here started while the songs were read
        }
        let before = inner.remote.take();
        if before.as_ref().map(|b| &b.device.id) != Some(&elsewhere.device.id) {
            log::info!("connect: {} plays, shown here", elsewhere.device.name);
        }
        let state = &elsewhere.state;
        let opens = state.playing
            && track.is_some()
            && before.as_ref().is_none_or(|before| {
                !before.state.playing || before.state.context != state.context
            });
        let liked = track
            .as_ref()
            .and_then(|t| t.id.as_ref())
            .is_some_and(|id| locked(&self.saved).contains(id));
        inner.remote = Some(Remote {
            device: elsewhere.device,
            state: elsewhere.state,
            heard: SystemTime::now(),
            track,
            next,
            liked,
        });
        self.publish(&inner);
        drop(inner);
        if opens {
            self.show_player();
        }
    }

    /// A song another device plays, from the queue, a kept list or Spotify, or `None` when it
    /// cannot be read in `REMOTE_READ`.
    async fn read_remote(&self, id: &str) -> Option<Track> {
        match tokio::time::timeout(REMOTE_READ, self.find_track(id)).await {
            Ok(Ok(track)) => Some(track),
            Ok(Err(error)) => {
                log::warn!("connect: cannot read {id}, which plays elsewhere: {error:#}");
                None
            }
            Err(_) => {
                log::warn!("connect: reading {id}, which plays elsewhere, took too long");
                None
            }
        }
    }

    /// Sends `command` to the device that plays elsewhere and shows what it asks at once, until
    /// that device's next report. Says whether there was one to send it to; without one the
    /// caller acts here.
    fn steer(&self, command: Command) -> bool {
        let Some(link) = &self.link else {
            return false;
        };
        let mut inner = self.lock();
        let Some(remote) = inner.remote.as_mut().filter(|r| r.track.is_some()) else {
            return false;
        };
        log::info!(
            "connect: asking {} to {}",
            remote.device.name,
            command_name(&command)
        );
        let held = Arc::make_mut(&mut remote.state);
        match &command {
            Command::Play | Command::Pause => {
                held.position = held.live_position();
                held.stamp = Some(SystemTime::now());
                held.playing = matches!(command, Command::Play);
            }
            Command::Seek(at) => {
                held.position = *at;
                held.stamp = Some(SystemTime::now());
            }
            Command::Shuffle(on) => held.shuffle = Some(*on),
            Command::Repeat(mode) => held.repeat = Some(*mode),
            _ => {}
        }
        link.send(Request::Control(remote.device.id.clone(), command));
        self.publish(&inner);
        true
    }

    /// The device that plays elsewhere, while one is shown.
    fn remote_device(&self) -> Option<Device> {
        let inner = self.lock();
        let remote = inner.remote.as_ref().filter(|r| r.track.is_some())?;
        Some(remote.device.clone())
    }

    /// Marks a play started here: the playback shown from elsewhere goes, and reports of it from
    /// before the play are not shown again (`LOCAL_GRACE`).
    fn play_here(inner: &mut Inner) {
        inner.remote = None;
        inner.local_at = Some(Instant::now());
    }

    /// Starts `track` inside `context` on Soloist over Spotify Connect, as a phone does, for the
    /// soloist crate (`soloist::start_inside`). Says whether Soloist is there to be asked.
    fn start_on_soloist(&self, track: &str, context: &str) -> bool {
        let (Some(link), Some(device)) = (&self.link, self.soloist_device()) else {
            return false;
        };
        let (shuffle, repeat) = {
            let inner = self.lock();
            (inner.shuffle, inner.repeat)
        };
        let collection = if let Some(id) = context.strip_prefix("spotify:playlist:") {
            Collection::Playlist(id.to_owned())
        } else if let Some(id) = context.strip_prefix("spotify:album:") {
            Collection::Album(id.to_owned())
        } else if context == soloist::SAVED {
            Collection::Saved
        } else {
            return false;
        };
        let Some(id) = track.strip_prefix("spotify:track:") else {
            return false;
        };
        *locked(&self.sent_start) = Some((id.to_owned(), Instant::now()));
        link.send(Request::Control(
            device,
            Command::Start(Start {
                state: Arc::new(Snapshot {
                    track: Some(QueuedTrack::new(id.to_owned(), false)),
                    context: Some(collection),
                    playing: true,
                    shuffle: Some(shuffle),
                    repeat: Some(repeat.remote()),
                    ..Snapshot::default()
                }),
                preserve_queue: false,
                restart: true,
            }),
        ));
        true
    }

    /// With Soloist, it is the TV on the account's device list (named like this device): once it
    /// is signed in, this device leaves the list, so the phone shows one TV, and only watches what
    /// plays elsewhere (`on_roster`); when Soloist has not been signed in for `SOLOIST_GONE`, this
    /// device comes back, so the TV never drops off the list.
    async fn one_device(self: Arc<Self>, link: Arc<Connect>) {
        let mut listed = true;
        let mut down_since: Option<Instant> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let up = soloist::signed_in();
            down_since = match up {
                true => None,
                false => down_since.or_else(|| Some(Instant::now())),
            };
            if up && listed {
                listed = false;
                link.send(Request::Observe);
                log::info!(
                    "connect: Soloist is on the device list as the TV, this device only watches \
                     ({} ms after the start)",
                    since_start()
                );
            } else if !listed && down_since.is_some_and(|since| since.elapsed() >= SOLOIST_GONE) {
                listed = true;
                link.send(Request::Enable(true));
                log::warn!("connect: Soloist is not signed in, this device is back on the list");
            }
        }
    }

    /// Brings Soloist's cached songs back to their limit once nothing has played on the TV for a
    /// while, once for each time it goes quiet, and at the end (`quit`). While the TV plays they are
    /// left alone up to `TRIM_FULL_MB`. What another device plays does not
    /// count: it is not in that cache.
    async fn keep_cache_small(self: Arc<Self>) {
        let trim = |over| tokio::task::spawn_blocking(move || soloist::trim_cache(over));
        let mut quiet: Option<Instant> = None;
        let mut trimmed = false;
        loop {
            tokio::time::sleep(TRIM_LOOK).await;
            let playing = matches!(self.lock().status.state, "playing" | "loading");
            if playing {
                quiet = None;
                trimmed = false;
                trim(TRIM_FULL_MB).await.ok();
                continue;
            }
            let since = *quiet.get_or_insert_with(Instant::now);
            if !trimmed && since.elapsed() >= TRIM_QUIET {
                trimmed = true;
                trim(0).await.ok();
            }
        }
    }

    /// Drops the playback shown from another device once the TV wakes up. It is from before the TV
    /// slept (last night's song stood there as playing on the phone), and what plays now
    /// comes as soon as Spotify is connected again.
    async fn forget_asleep(self: Arc<Self>) {
        loop {
            let (running, wall) = (Instant::now(), SystemTime::now());
            tokio::time::sleep(WAKE_LOOK).await;
            let slept = wall
                .elapsed()
                .unwrap_or_default()
                .saturating_sub(running.elapsed());
            if slept < ASLEEP {
                continue;
            }
            log::info!("serve: the TV slept for {} min", slept.as_secs() / 60);
            let mut inner = self.lock();
            if let Some(old) = inner.remote.take_if(|remote| remote.heard <= wall) {
                log::info!(
                    "connect: {} played before that, no longer shown",
                    old.device.name
                );
                self.publish(&inner);
            }
        }
    }

    /// The TV's volume moved (the remote, another app): show it here.
    fn on_tv_volume(&self, level: f32) {
        let mut inner = self.lock();
        if (inner.status.volume - level).abs() < 0.005 {
            return;
        }
        inner.status.volume = level;
        self.publish(&inner);
    }

    /// Plays `list` from `index`, in `context` or, when Spotify alone knows it, `foreign`. `shuffle`, when given, goes with the play: set on its own before it,
    /// it would go to the phone while that plays.
    fn start(
        &self,
        list: Vec<Track>,
        index: usize,
        context: Option<Collection>,
        foreign: Option<String>,
        shuffle: Option<bool>,
    ) -> Result<()> {
        let list = playable(list);
        if list.is_empty() {
            return Err(anyhow!("nothing playable"));
        }
        let mut inner = self.lock();
        if let Some(on) = shuffle.filter(|on| *on != inner.shuffle) {
            self.tell_soloist(&inner, Command::Shuffle(on));
            inner.shuffle = on;
            inner.status.shuffle = on;
        }
        inner.index = index.min(list.len() - 1);
        inner.queued = 0;
        inner.radio = 0;
        inner.extra.clear();
        inner.theirs.clear();
        inner.handed = false;
        inner.original = list.clone();
        inner.queue = list;
        inner.context = context;
        inner.foreign = foreign;
        inner.claimed = true;
        Self::play_here(&mut inner);
        // Soloist shuffles a collection itself, and the queue follows it (`follow_listing`)
        if inner.shuffle && !self.ordered(&inner) {
            let from = inner.index + 1;
            fastrand::shuffle(&mut inner.queue[from..]);
        }
        self.load_current(&mut inner)
    }

    fn load_current(&self, inner: &mut Inner) -> Result<()> {
        self.load_at(inner, Duration::ZERO, true)
    }

    /// Loads the queue's current track at `at`, playing or paused.
    fn load_at(&self, inner: &mut Inner, at: Duration, play: bool) -> Result<()> {
        inner.loads += 1;
        inner.loaded = Instant::now();
        if let Some(Sleep::Song(furthest)) = &mut inner.sleep {
            *furthest = Duration::ZERO; // another song, which is the last one now
        }
        inner.failures = Failures::default();
        inner.unloaded = false;
        let Some(track) = inner.queue.get(inner.index).map(dto) else {
            inner.status.state = "idle";
            inner.status.position_ms = 0;
            self.publish(inner);
            return Ok(());
        };
        self.player.within(within(inner));
        if play {
            self.player.load(&track.id, at, false)?;
        } else {
            self.player.load_paused_at(&track.id, at)?;
        }
        self.draw(inner, track, at, if play { "loading" } else { "paused" });
        self.line_up(inner);
        Ok(())
    }

    /// Makes the queue's current track the one shown, at `at`.
    fn draw(&self, inner: &mut Inner, track: TrackDto, at: Duration, state: &'static str) {
        inner.status.liked = locked(&self.saved).contains(&track.id);
        inner.status.state = state;
        inner.status.position_ms = ms(at);
        inner.status.duration_ms = track.duration_ms;
        inner.status.track = Some(track);
        inner.status.index = inner.index;
        inner.status.queue_len = inner.queue.len();
        self.publish(inner);
    }

    /// Goes on with what is paused here, or loads it again when it could not be played.
    fn resume(&self) -> Result<()> {
        let mut inner = self.lock();
        if inner.unloaded {
            return self.load_current(&mut inner);
        }
        drop(inner);
        self.player.play();
        Ok(())
    }

    fn halt(&self) {
        let mut inner = self.lock();
        if inner.unloaded {
            // between a song that failed and the next: the player has nothing to pause
            inner.status.state = "paused";
            self.publish(&inner);
        }
        drop(inner);
        self.player.pause();
    }

    /// The current song cannot be played: the next one is tried after `FAILURE_WAIT`, and after
    /// `FAILURE_LIMIT` in a row, or with nothing after it, the queue stops (`give_up`).
    fn failed(self: &Arc<Self>, inner: &mut Inner) {
        let Some(track) = inner.queue.get(inner.index).filter(|_| !inner.unloaded) else {
            return;
        };
        let name = track.name.clone();
        let id = track.id.clone();
        inner.unloaded = true;
        inner.failures.count += 1;
        inner.failures.first = inner.failures.first.take().or(id);
        log::warn!(
            "serve: {name} could not be played ({} in a row)",
            inner.failures.count
        );
        if inner.remote.is_some() {
            inner.status.state = "paused";
            return self.publish(inner);
        }
        if matches!(inner.sleep, Some(Sleep::Song(_))) {
            return self.fall_asleep(inner);
        }
        let last = inner.index + 1 >= inner.queue.len() && inner.repeat == Repeat::Off;
        if inner.failures.count >= FAILURE_LIMIT || last {
            return self.give_up(inner, &name);
        }
        self.toast(&format!("Skipping {name}: it could not be played"));
        inner.status.state = "loading";
        self.publish(inner);
        let (app, load) = (self.clone(), inner.loads);
        tokio::spawn(async move {
            tokio::time::sleep(FAILURE_WAIT).await;
            let mut inner = app.lock();
            let waiting = inner.loads == load && inner.status.state == "loading";
            if !waiting || inner.remote.is_some() {
                return;
            }
            let failures = inner.failures.clone();
            if let Err(error) = app.advance(&mut inner, false) {
                log::warn!("serve: cannot skip a song that failed: {error:#}");
            }
            inner.failures = failures;
        });
    }

    /// Stops the queue at the first of the songs that failed, for Play to try again.
    fn give_up(&self, inner: &mut Inner, name: &str) {
        let failures = std::mem::take(&mut inner.failures);
        let first = failures
            .first
            .and_then(|id| place_of(&inner.queue, inner.index, &id));
        if let Some(first) = first.filter(|first| *first != inner.index) {
            inner.index = first;
            inner.queued = 0;
        }
        if let Some(track) = inner.queue.get(inner.index).map(dto) {
            self.draw(inner, track, Duration::ZERO, "paused");
        }
        self.toast(&match failures.count {
            1 => format!("{name} could not be played. Press Play to try again"),
            count => format!("{count} songs in a row could not be played. Press Play to try again"),
        });
    }

    /// Sets the sleep timer, or takes it back.
    fn set_sleep(self: &Arc<Self>, sleep: Option<Sleep>) {
        let mut inner = self.lock();
        inner.sleep = sleep;
        log::info!("sleep: {sleep:?}");
        self.publish(&inner);
        if sleep.is_some() {
            tokio::spawn(self.clone().watch_sleep(sleep));
        }
    }

    /// Waits for the timer, and then looks after the song it waits for: its end is seen by
    /// `on_event`, unless it was paused, moved to another device or otherwise never came to it.
    async fn watch_sleep(self: Arc<Self>, mut watched: Option<Sleep>) {
        loop {
            let wait = match watched {
                Some(Sleep::At(at)) => at.saturating_duration_since(Instant::now()),
                Some(Sleep::Song(_)) => {
                    let inner = self.lock();
                    let left = inner
                        .status
                        .duration_ms
                        .saturating_sub(inner.status.position_ms);
                    Duration::from_millis(left) + SONG_OVER
                }
                None => return,
            };
            tokio::time::sleep(wait).await;
            let mut inner = self.lock();
            let plays =
                inner.remote.is_none() && matches!(inner.status.state, "playing" | "loading");
            match inner.sleep {
                // another timer, with a watch of its own, or none
                Some(Sleep::At(at)) if watched != Some(Sleep::At(at)) => return,
                None => return,
                Some(Sleep::At(_)) if plays => {
                    log::info!("sleep: the time is up, this song is the last");
                    let at = Duration::from_millis(inner.status.position_ms);
                    inner.sleep = Some(Sleep::Song(at));
                    self.publish(&inner);
                }
                Some(Sleep::At(_)) => return self.fall_asleep(&mut inner),
                // skipped, or taken back in: the one that plays now is the last
                Some(Sleep::Song(_)) if plays => {}
                Some(Sleep::Song(_)) => {
                    log::info!("sleep: the song it waited for stopped, the timer is off");
                    inner.sleep = None;
                    return self.publish(&inner);
                }
            }
            watched = inner.sleep;
        }
    }

    /// The sleep timer's end: what plays here stops, at the start of the song after it, and the TV is
    /// turned off if it is Mareea that is watched. What another device plays goes on.
    fn fall_asleep(self: &Arc<Self>, inner: &mut Inner) {
        inner.sleep = None;
        if inner.remote.is_none() && matches!(inner.status.state, "playing" | "loading") {
            let stays = inner.repeat == Repeat::One;
            if !stays {
                inner.index += 1;
                inner.queued = inner.queued.saturating_sub(1);
            }
            if inner.index >= inner.queue.len() {
                inner.index = 0;
                inner.queued = 0;
            }
            // Soloist is in the next song already, and a load of it, paused, stops it there
            if let Err(error) = self.load_at(inner, Duration::ZERO, false) {
                log::warn!("sleep: cannot hold the next song: {error:#}");
                self.player.pause();
            }
        }
        self.publish(inner);
        tokio::spawn(self.clone().turn_off());
    }

    /// Turns the TV off, as the remote does, unless something else than Mareea is on it.
    async fn turn_off(self: Arc<Self>) {
        if !self.settings().sleep_off {
            return log::info!("sleep: the music stopped, the TV is to stay on");
        }
        let front = front_app().await.unwrap_or_default();
        let ours = front == APP
            || (front == SCREEN_SAVER_APP
                && (self.ui_covered.load(Ordering::Acquire)
                    || !self.ui_away.load(Ordering::Acquire)));
        if !ours {
            return log::info!("sleep: the music stopped, the TV stays on ({front} is in front)");
        }
        match crate::luna::call(POWER_OFF, r#"{"reason":"remoteKey"}"#).await {
            Ok(()) => log::info!("sleep: the music stopped, the TV is turned off"),
            Err(error) => log::warn!("sleep: cannot turn the TV off: {error:#}"),
        }
    }

    /// Asks for the playback of the device shown to come here, as picking the TV on it does, and
    /// says so when it did not.
    fn move_here(self: &Arc<Self>) -> Result<()> {
        let (Some(link), Some(from)) = (&self.link, self.remote_device()) else {
            return Err(anyhow!("Nothing plays on another device"));
        };
        // Soloist is the TV on the device list while it is signed in
        let here = match self.soloist && soloist::signed_in() {
            true => self.soloist_device(),
            false => None,
        };
        let here = here.unwrap_or_else(|| link.device().to_owned());
        log::info!("connect: moving playback here from {}", from.name);
        link.send(Request::Transfer(here));
        let app = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(MOVE_PATIENCE).await;
            if app.remote_device().is_some_and(|still| still.id == from.id) {
                log::warn!("connect: the playback of {} did not come here", from.name);
                app.toast(&format!("Could not move the music from {}", from.name));
            }
        });
        Ok(())
    }

    fn settings(&self) -> Settings {
        locked(&self.settings).clone()
    }

    /// Changes the settings `change` names, keeps them and tells every UI.
    fn set_settings(&self, change: &serde_json::Value) -> Result<Settings> {
        let (before, now) = {
            let mut settings = locked(&self.settings);
            let now = settings.with(change)?;
            (std::mem::replace(&mut *settings, now.clone()), now)
        };
        if now == before {
            return Ok(now);
        }
        log::info!("settings: {change}");
        if let Err(error) = now.save() {
            log::warn!("settings: {error:#}");
            self.toast("This setting holds only until the next restart: it could not be saved");
        }
        let _ = self.tx.send(settings_json(&now));
        if now.autoplay && !before.autoplay {
            self.moved.notify_one(); // the queue may be at its end already
        }
        Ok(now)
    }

    /// Has every UI on screen say `text` for a moment.
    fn toast(&self, text: &str) {
        let _ = self
            .tx
            .send(serde_json::json!({ "toast": text }).to_string());
    }

    /// Tells the engine which track comes next ("Up next"), so it goes on to it without a gap:
    /// librespot fetches it ahead, Soloist gets it on its own queue near the end of this one, so it
    /// never goes on to a track of its own choosing (Spotify's order, shuffle or autoplay). Asked
    /// again whenever what comes next changes.
    fn line_up(&self, inner: &Inner) {
        self.player.unline();
        if let Some(id) = upcoming(inner).and_then(|t| t.id.as_deref())
            && let Err(error) = self.player.preload(id, true)
        {
            log::debug!("playback: cannot line up {id}: {error:#}");
        }
        self.moved.notify_one();
    }

    /// Keeps the music going past the end of the queue, as Spotify's autoplay does: with at most
    /// `AUTOPLAY_AHEAD` tracks left after the current one, the radio of the last one goes after
    /// it, without what the queue already holds. Repeat needs none.
    async fn top_up(&self) {
        if !self.settings().autoplay {
            return;
        }
        // what comes after a song of a list only Spotify knows is listed a moment after it starts
        loop {
            let settle = {
                let inner = self.lock();
                match inner.foreign.is_some() && !inner.handed {
                    true => FOREIGN_SETTLE.saturating_sub(inner.loaded.elapsed()),
                    false => Duration::ZERO,
                }
            };
            if settle.is_zero() {
                break;
            }
            // or until something else plays
            tokio::time::timeout(settle, self.moved.notified())
                .await
                .ok();
        }
        let (seed, heard) = {
            let inner = self.lock();
            let ahead = inner.queue.len().saturating_sub(inner.index + 1);
            if inner.repeat != Repeat::Off || ahead > AUTOPLAY_AHEAD || inner.status.state == "idle"
            {
                return;
            }
            let Some(seed) = inner.queue.last().cloned() else {
                return;
            };
            let heard = inner.queue.iter().filter_map(|t| t.id.clone());
            (seed, heard.collect::<HashSet<_>>())
        };
        let Some(id) = seed.id.as_deref() else {
            return;
        };
        let mut tracks = match self.api.track_radio(id, None).await {
            Ok((tracks, _)) => tracks,
            Err(error) => {
                return log::warn!("autoplay: no radio of {}: {error:#}", seed.name);
            }
        };
        station::unheard(&mut tracks, &heard);
        if tracks.is_empty() {
            return log::info!("autoplay: the radio of {} has nothing new", seed.name);
        }
        let mut inner = self.lock();
        // another play, repeat or a song queued last meanwhile: that change is looked at on its own
        let last = inner.queue.last().and_then(|t| t.id.as_deref());
        if inner.repeat != Repeat::Off || last != Some(id) {
            return;
        }
        log::info!(
            "autoplay: {} songs of the radio of {} go after it",
            tracks.len(),
            seed.name
        );
        // the last track ended, or was skipped, before its radio was read
        let waiting = inner.index >= inner.queue.len() && inner.remote.is_none();
        inner.radio += tracks.len();
        inner.original.extend(tracks.iter().cloned());
        inner.queue.extend(tracks);
        if waiting {
            if let Err(error) = self.load_current(&mut inner) {
                log::warn!("autoplay: cannot go on: {error:#}");
            }
            return;
        }
        inner.status.queue_len = inner.queue.len();
        self.publish(&inner);
        self.line_up(&inner);
        self.handing.notify_one();
    }

    /// Moves on after a track, as the repeat mode says.
    fn advance(&self, inner: &mut Inner, finished: bool) -> Result<()> {
        if finished && inner.repeat == Repeat::One {
            return self.load_current(inner);
        }
        inner.index += 1;
        inner.queued = inner.queued.saturating_sub(1);
        if inner.index >= inner.queue.len() && inner.repeat != Repeat::Off {
            inner.index = 0;
            inner.queued = 0;
        }
        self.load_current(inner)
    }

    fn step(&self, forward: bool) -> Result<()> {
        let mut inner = self.lock();
        if forward {
            return self.advance(&mut inner, false);
        }
        if inner.index == 0 && inner.unloaded {
            return self.load_current(&mut inner);
        }
        if inner.status.position_ms > 3_000 || inner.index == 0 {
            self.player.seek(Duration::ZERO);
            return Ok(());
        }
        inner.index -= 1;
        self.load_current(&mut inner)
    }

    /// Plays the queue from `index`, or from where `track` is by now, when the queue moved since the
    /// UI listed it.
    fn jump(&self, index: usize, track: Option<&str>) -> Result<()> {
        let mut inner = self.lock();
        let index = match track {
            Some(track) => place_of(&inner.queue, index, track),
            None => Some(index).filter(|at| *at < inner.queue.len()),
        }
        .ok_or_else(|| anyhow!("That song is no longer in the queue"))?;
        // queued songs jumped over are gone by; jumping back, a new one goes right after the jump
        inner.queued = match index > inner.index {
            true => inner.queued.saturating_sub(index - inner.index),
            false => 0,
        };
        inner.index = index;
        self.load_current(&mut inner)
    }

    /// Whether Soloist orders what comes next: it plays inside the queue's collection, or took the
    /// queue itself.
    fn ordered(&self, inner: &Inner) -> bool {
        let own = inner.index < inner.queue.len().saturating_sub(inner.radio);
        self.soloist && own && (inner.context.is_some() || inner.foreign.is_some() || inner.handed)
    }

    /// Sends Soloist a command over Spotify Connect, as a phone does, when it plays what is shown
    /// here, so it and every app of the account have the change too.
    fn tell_soloist(&self, inner: &Inner, command: Command) {
        if !self.soloist || inner.remote.is_some() || inner.status.state == "idle" {
            return;
        }
        if let (Some(link), Some(device)) = (&self.link, self.soloist_device()) {
            link.send(Request::Control(device, command));
        }
    }

    fn soloist_device(&self) -> Option<String> {
        locked(&self.roster_devices)
            .iter()
            .find(|d| d.name == self.device_name)
            .map(|d| d.id.clone())
    }

    /// Soloist's shuffle or repeat changed, or what it lists next (`soloist::follow_order`).
    async fn follow_order(self: &Arc<Self>, order: soloist::Order) {
        match order {
            soloist::Order::Options { shuffle, repeat } => {
                let mut inner = self.lock();
                let (wanted, repeating) = (inner.shuffle, inner.repeat);
                let repeat = Repeat::from_remote(repeat);
                if (shuffle, repeat) == (wanted, repeating) {
                    return;
                }
                // just started from the TV, which shows how it plays: not as it last played
                let started = locked(&self.started_at).is_some_and(|at| at.elapsed() < ASSERT);
                if started {
                    if shuffle != wanted {
                        self.tell_soloist(&inner, Command::Shuffle(wanted));
                    }
                    if repeat != repeating {
                        self.tell_soloist(&inner, Command::Repeat(repeating.remote()));
                    }
                    return;
                }
                log::info!(
                    "order: Soloist is on shuffle {shuffle}, repeat {}",
                    repeat.as_str()
                );
                self.apply_shuffle(&mut inner, shuffle);
                self.apply_repeat(&mut inner, repeat);
            }
            soloist::Order::Listing {
                track,
                queued,
                upcoming,
            } => {
                *locked(&self.listed) = Some(Listed {
                    track: track.clone(),
                    queued: queued.clone(),
                    upcoming: upcoming.clone(),
                });
                self.follow_listing(&track, queued, upcoming).await;
                self.handing.notify_one();
            }
        }
    }

    /// Gives Soloist the songs that come next where it has no collection to take them from (a
    /// song on its own, a search, an artist's songs, autoplay's), as Spotify lists what it picks
    /// itself, so the account's apps show them. Says whether it did: Spotify refuses one that came
    /// before it knew of the song that plays, so the caller looks again.
    fn hand_on(&self) -> bool {
        let mut inner = self.lock();
        let last = inner.index + 1 == inner.queue.len().saturating_sub(inner.radio);
        let in_list = within(&inner).is_some() || (inner.foreign.is_some() && !inner.handed);
        if inner.remote.is_some() || (in_list && !last) {
            return false;
        }
        let listed = locked(&self.listed).clone();
        let current = inner.queue.get(inner.index).and_then(|t| t.id.as_ref());
        let Some(listed) = listed.filter(|listed| Some(&listed.track) == current) else {
            return false;
        };
        let next: Vec<String> = inner
            .queue
            .iter()
            .skip(inner.index + 1)
            .filter_map(|t| t.id.clone())
            .filter(|id| !listed.queued.contains(id))
            .take(HANDED_ON)
            .collect();
        if listed.upcoming.first().is_some_and(|id| next.contains(id)) {
            // it has them, and their order is its own from here: autoplay's are songs like any other
            if !inner.handed {
                let from = inner.queue.len().saturating_sub(inner.radio);
                let added = inner.queue[from..].iter().filter_map(|t| t.id.clone());
                let added = added.collect::<Vec<_>>();
                inner.extra.extend(added);
                inner.radio = 0;
                inner.handed = true;
            }
            return false;
        }
        if next.is_empty() {
            return false;
        }
        log::info!("order: handing {} songs on to Soloist", next.len());
        let queued = listed.queued.into_iter();
        let queued = queued.map(|id| QueuedTrack::new(id, true));
        let picked = next.into_iter().map(|id| QueuedTrack {
            suggested: true,
            ..QueuedTrack::new(id, false)
        });
        let upcoming = queued.chain(picked).collect();
        self.tell_soloist(&inner, Command::SetQueue { upcoming });
        true
    }

    /// Puts the queue in the order Soloist plays its collection in, with what was queued from
    /// Spotify's apps: after the current track come the songs queued here, the ones queued there,
    /// the collection's as listed, the rest of it, and autoplay's.
    async fn follow_listing(
        self: &Arc<Self>,
        track: &str,
        queued: Vec<String>,
        upcoming: Vec<String>,
    ) {
        let current = |inner: &Inner| {
            self.ordered(inner)
                && inner.queue.get(inner.index).and_then(|t| t.id.as_deref()) == Some(track)
        };
        // of a list only Spotify knows, every song is news the first time it is listed
        let news: Vec<String> = {
            let inner = self.lock();
            if !current(&inner) {
                return;
            }
            let has = |id: &String| inner.original.iter().any(|t| t.id.as_ref() == Some(id));
            match inner.foreign.is_some() && !inner.handed {
                true => upcoming.iter().filter(|id| !has(id)).cloned().collect(),
                false => Vec::new(),
            }
        };
        let news = self.resolve(news).await;
        let mut added = Vec::new();
        for id in &queued {
            match self.find_track(id).await {
                Ok(track) => added.push(track),
                Err(error) => log::warn!("order: cannot read the queued {id}: {error:#}"),
            }
        }
        let mut inner = self.lock();
        if !current(&inner) {
            return;
        }
        let foreign = inner.foreign.is_some() && !inner.handed;
        let mut own = inner.original.len().saturating_sub(inner.radio);
        for track in news {
            if !inner.original.iter().any(|t| t.id == track.id) {
                inner.original.insert(own, track);
                own += 1;
            }
        }
        let collection: HashMap<&str, &Track> = inner.original[..own]
            .iter()
            .filter_map(|t| Some((t.id.as_deref()?, t)))
            .filter(|(id, _)| inner.handed || !inner.extra.contains(*id))
            .collect();
        let before: HashSet<&str> = inner.queue[..inner.index]
            .iter()
            .filter_map(|t| t.id.as_deref())
            .collect();
        // Past the collection's end Soloist lists songs of its own, and on repeat the collection
        // over again.
        let mut seen: HashSet<&str> = HashSet::from([track]);
        let mut listed = Vec::new();
        for id in &upcoming {
            let loops = foreign || inner.handed || (!inner.shuffle && inner.repeat != Repeat::Off);
            if loops && before.contains(&**id) {
                break;
            }
            let Some(track) = collection.get(&**id) else {
                if foreign {
                    continue; // one that cannot be read or played
                }
                break;
            };
            if !seen.insert(id) {
                break;
            }
            listed.push((*track).clone());
        }
        if listed.is_empty() && added.is_empty() && inner.theirs.is_empty() {
            return;
        }
        let there: HashSet<String> = queued.into_iter().collect();
        let id = |t: &Track| t.id.clone().unwrap_or_default();
        let from = inner.index + 1;
        let hand = (from + inner.queued).min(inner.queue.len());
        let tail = inner.queue.len().saturating_sub(inner.radio).max(hand);
        let mut queue: Vec<Track> = inner.queue[..inner.index]
            .iter()
            .filter(|t| !seen.contains(id(t).as_str()))
            .cloned()
            .collect();
        let index = queue.len();
        queue.push(inner.queue[inner.index].clone());
        queue.extend(
            inner.queue[from..hand]
                .iter()
                .filter(|t| !there.contains(&id(t)) && !inner.theirs.contains(&id(t)))
                .cloned(),
        );
        queue.extend(added.iter().cloned());
        let by_hand = queue.len() - index - 1;
        let rest = inner.queue[hand..tail]
            .iter()
            .filter(|t| !seen.contains(id(t).as_str()))
            .cloned()
            .collect::<Vec<_>>();
        queue.extend(listed);
        queue.extend(rest);
        let radio = inner.queue[tail..]
            .iter()
            .filter(|t| !there.contains(&id(t)))
            .cloned()
            .collect::<Vec<_>>();
        let radio_len = radio.len();
        queue.extend(radio);
        let foreign: Vec<String> = there
            .iter()
            .filter(|id| !collection.contains_key(id.as_str()))
            .cloned()
            .collect();
        let same = queue.len() == inner.queue.len()
            && queue.iter().zip(&inner.queue).all(|(a, b)| a.id == b.id);
        inner.extra.extend(foreign);
        inner.theirs = there;
        inner.queued = by_hand;
        inner.radio = radio_len;
        if same {
            return;
        }
        log::info!(
            "order: the queue follows Soloist's, {} queued, {} in all",
            inner.theirs.len(),
            queue.len()
        );
        inner.queue = queue;
        inner.index = index;
        inner.status.index = index;
        inner.status.queue_len = inner.queue.len();
        self.publish(&inner);
        self.line_up(&inner);
    }

    fn set_shuffle(&self, on: bool) {
        let mut inner = self.lock();
        if inner.shuffle == on {
            return;
        }
        self.tell_soloist(&inner, Command::Shuffle(on));
        self.apply_shuffle(&mut inner, on);
    }

    fn apply_shuffle(&self, inner: &mut Inner, on: bool) {
        if inner.shuffle == on {
            return;
        }
        inner.shuffle = on;
        if on && self.ordered(inner) && !inner.handed {
            // Soloist's order follows (`follow_listing`); songs it was given it does not shuffle
        } else if on {
            // the songs queued by hand stay next, the ones autoplay added stay last
            let from = (inner.index + 1 + inner.queued).min(inner.queue.len());
            let to = inner.queue.len().saturating_sub(inner.radio).max(from);
            fastrand::shuffle(&mut inner.queue[from..to]);
        } else if let Some(current) = inner.queue.get(inner.index).map(|t| t.id.clone()) {
            inner.queued = 0;
            inner.queue = inner.original.clone();
            inner.index = inner
                .queue
                .iter()
                .position(|t| t.id == current)
                .unwrap_or(0);
            inner.status.index = inner.index;
        } else {
            inner.queue = inner.original.clone();
        }
        inner.status.shuffle = on;
        self.publish(inner);
        self.line_up(inner);
    }

    /// Puts `track` in the queue the way Spotify does: `next` right after the current track,
    /// otherwise after the songs queued so far and before the rest of the list. It also goes into
    /// the unshuffled order, after the current track there, so turning shuffle off keeps it.
    fn enqueue(&self, track: Track, next: bool) {
        let mut inner = self.lock();
        let ahead = if next { 0 } else { inner.queued };
        let at = (inner.index + 1 + ahead).min(inner.queue.len());
        let current = inner.queue.get(inner.index).and_then(|t| t.id.clone());
        let in_original = current
            .and_then(|id| {
                inner
                    .original
                    .iter()
                    .position(|t| t.id.as_deref() == Some(id.as_str()))
            })
            .map_or(inner.original.len(), |i| {
                (i + 1 + ahead).min(inner.original.len())
            });
        if let Some(id) = &track.id
            && !inner.original.iter().any(|t| t.id.as_ref() == Some(id))
        {
            inner.extra.insert(id.clone());
        }
        inner.original.insert(in_original, track.clone());
        inner.queue.insert(at, track);
        inner.queued += 1;
        inner.status.queue_len = inner.queue.len();
        self.publish(&inner);
        self.line_up(&inner);
    }

    /// Queues a track from this device's UI, on Soloist's queue too where its order is followed, so
    /// the account's apps show it. That queue only grows at its end, so a track to play next goes
    /// there only when nothing else waits.
    fn queue_up(&self, track: Track, next: bool) {
        let id = track.id.clone();
        let first = self.lock().queued == 0;
        self.enqueue(track, next);
        let inner = self.lock();
        if let Some(id) = id.filter(|_| self.ordered(&inner) && (first || !next)) {
            let added_by = None;
            self.tell_soloist(&inner, Command::Enqueue { id, added_by });
        }
    }

    /// The track `id` as it is known here, else read from Spotify.
    async fn find_track(&self, id: &str) -> Result<Track> {
        if let Some(track) = self.known(&[id.to_owned()]).remove(id) {
            return Ok(track);
        }
        let track = self.api.track(id).await?;
        self.remember(std::slice::from_ref(&track));
        Ok(track)
    }

    /// The tracks of `ids` that the queue, a kept list or the songs lately read hold, by id.
    fn known(&self, ids: &[String]) -> HashMap<String, Track> {
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut known = HashMap::new();
        let mut take = |track: &Track| {
            if let Some(id) = track.id.as_deref()
                && wanted.contains(id)
                && !known.contains_key(id)
            {
                known.insert(id.to_owned(), track.clone());
            }
        };
        self.lock().queue.iter().for_each(&mut take);
        locked(&self.songs).values().for_each(&mut take);
        locked(&self.lists)
            .values()
            .flat_map(|(_, list)| list.iter())
            .for_each(&mut take);
        known
    }

    /// Keeps songs read on their own for the next time they are asked for.
    fn remember(&self, tracks: &[Track]) {
        let mut songs = locked(&self.songs);
        if songs.len() + tracks.len() > SONGS_KEPT {
            songs.clear();
        }
        songs.extend(
            tracks
                .iter()
                .filter_map(|track| Some((track.id.clone()?, track.clone()))),
        );
    }

    fn set_repeat(&self, repeat: Repeat) {
        let mut inner = self.lock();
        if inner.repeat != repeat {
            self.tell_soloist(&inner, Command::Repeat(repeat.remote()));
        }
        self.apply_repeat(&mut inner, repeat);
    }

    fn apply_repeat(&self, inner: &mut Inner, repeat: Repeat) {
        inner.repeat = repeat;
        inner.status.repeat = repeat.as_str();
        // repeating the collection goes back to its start, not on into autoplay's songs
        let own = inner.queue.len().saturating_sub(inner.radio);
        if repeat == Repeat::All && inner.index < own {
            let original = inner.original.len().saturating_sub(inner.radio);
            inner.queue.truncate(own);
            inner.original.truncate(original);
            inner.radio = 0;
            inner.status.queue_len = own;
        }
        self.publish(inner);
        self.line_up(inner);
    }

    fn on_event(self: &Arc<Self>, event: PlaybackEvent) {
        let mut inner = self.lock();
        let current = inner.status.track.as_ref().map(|t| t.id.clone());
        if let (Some(id), Some(current)) = (event.id(), current.as_deref())
            && id != current
        {
            return; // a late event of a track we already left
        }
        match event {
            PlaybackEvent::Loading { .. } => inner.status.state = "loading",
            PlaybackEvent::Playing { at, .. } => {
                inner.failures = Failures::default();
                inner.unloaded = false;
                inner.status.state = "playing";
                inner.status.position_ms = ms(at);
            }
            PlaybackEvent::Paused { at, .. } => {
                inner.status.state = "paused";
                inner.status.position_ms = ms(at);
            }
            PlaybackEvent::Position { at, .. } => {
                inner.status.position_ms = ms(at);
                if let Some(Sleep::Song(furthest)) = inner.sleep {
                    if at < REPEATED && furthest > at + REPEATED {
                        log::info!("sleep: the song started over, the last one was it");
                        return self.fall_asleep(&mut inner);
                    }
                    inner.sleep = Some(Sleep::Song(furthest.max(at)));
                }
            }
            PlaybackEvent::Seeked { at, .. } => {
                inner.status.position_ms = ms(at);
                if matches!(inner.sleep, Some(Sleep::Song(_))) {
                    inner.sleep = Some(Sleep::Song(at));
                }
            }
            PlaybackEvent::Length { duration, .. } => {
                inner.status.duration_ms = ms(duration);
            }
            // another device took over as the song ended here: going on would take playback back
            PlaybackEvent::Ended { .. } if inner.remote.is_some() => {
                log::info!("serve: the song ended as another device took over, nothing plays here");
                inner.status.state = "paused";
            }
            PlaybackEvent::Ended { .. } if matches!(inner.sleep, Some(Sleep::Song(_))) => {
                return self.fall_asleep(&mut inner);
            }
            PlaybackEvent::Ended { .. } => {
                // Soloist repeats a track itself, so one that ends was skipped
                if let Err(error) = self.advance(&mut inner, !self.soloist) {
                    log::warn!("serve: cannot load the next track: {error:#}");
                }
                return;
            }
            // one of Spotify's apps went back inside the collection, and that song plays already
            PlaybackEvent::SteppedBack { .. } => {
                inner.index = inner.index.saturating_sub(1);
                if let Err(error) = self.load_current(&mut inner) {
                    log::warn!("serve: cannot go back a track: {error:#}");
                }
                return;
            }
            PlaybackEvent::Unavailable { .. } => return self.failed(&mut inner),
            _ => return,
        }
        self.publish(&inner);
    }

    /// Another device started playback here: a UI on screen opens the full-screen player. The
    /// Mareea is never launched for it, so a play from Spotify while the TV shows something
    /// else only plays.
    fn show_player(&self) {
        let _ = self.tx.send(r#"{"open":"player"}"#.to_owned());
    }

    /// Reads a collection's tracks fresh and keeps the playable ones for `play`.
    async fn fetch_list(&self, kind: &str, id: &str) -> Result<Arc<Vec<Track>>> {
        let list = match kind {
            "playlist" => self.api.playlist_tracks(id).await?,
            "album" => self.api.album_tracks(id).await?,
            "artist" => self.api.artist_tracks(id).await?,
            "liked" => liked_newest_first(self.api.as_ref()).await?,
            "search" => self.api.search(id).await?,
            "track" => vec![self.api.track(id).await?],
            "radio" => self.radio(id).await?,
            other => return Err(anyhow!("unknown kind `{other}`")),
        };
        Ok(self.keep(list_key(kind, id), list))
    }

    /// Soloist plays a track one of Spotify's apps started on it (a song picked on the phone, with
    /// Soloist as the device that plays): sonorad follows it, and the load joins the track already
    /// playing (`soloist::follow_picks`). In Liked Songs, a playlist or an album, the queue becomes
    /// that, read here. Any other list, such as an artist's songs, only Spotify knows: the queue
    /// becomes what Soloist lists after the track (`Inner::foreign`).
    async fn follow_pick(self: &Arc<Self>, pick: soloist::Pick) {
        let context = pick.context.as_deref().unwrap_or_default();
        let known = if let Some(id) = context.strip_prefix("spotify:playlist:") {
            Some(("playlist", id, Collection::Playlist(id.to_owned())))
        } else if let Some(id) = context.strip_prefix("spotify:album:") {
            Some(("album", id, Collection::Album(id.to_owned())))
        } else if is_saved(context) {
            Some(("liked", "", Collection::Saved))
        } else {
            None
        };
        if let Some((kind, id, collection)) = known
            && let Ok(list) = self.list(kind, id).await
            && let Some(index) = list
                .iter()
                .position(|t| t.id.as_deref() == Some(pick.track.as_str()))
        {
            log::info!(
                "connect: following a pick on Soloist: {} ({kind}, song {} of {})",
                list[index].name,
                index + 1,
                list.len()
            );
            return self.followed(self.start(list.to_vec(), index, Some(collection), None, None));
        }
        let track = match self.find_track(&pick.track).await {
            Ok(track) => track,
            Err(error) => {
                return log::warn!("connect: cannot follow a pick on Soloist: {error:#}");
            }
        };
        // Picked from a search it plays in nothing but itself, and starts anew: autoplay follows it,
        // as on the phone.
        let alone = context == format!("spotify:track:{}", pick.track);
        let place = {
            let inner = self.lock();
            let at = place_of(&inner.queue, inner.index, &pick.track);
            // once the list ended and autoplay went on, a song of it starts it again
            let over = inner.handed && at.is_some_and(|at| at < inner.index);
            let same = context.is_empty() || (plays_in(&inner, context) && !over);
            (same && !inner.queue.is_empty()).then_some(at)
        };
        match place {
            // another song of what plays here
            Some(Some(at)) => {
                log::info!(
                    "connect: following a pick on Soloist: {}, song {} of the queue",
                    track.name,
                    at + 1
                );
                self.followed(self.jump(at, Some(&pick.track)));
            }
            // queued on the phone: it goes in next and plays, and the queue goes on after it
            Some(None) => {
                log::info!(
                    "connect: following a pick on Soloist: {} (queued)",
                    track.name
                );
                self.enqueue(track, true);
                self.followed(self.step(true));
            }
            None => {
                log::info!(
                    "connect: following a pick on Soloist: {} in {context}",
                    track.name
                );
                let foreign = (!alone && !context.is_empty()).then(|| context.to_owned());
                self.followed(self.start(vec![track], 0, None, foreign, None));
                // what comes after it may have been listed before it was started here
                let listed = locked(&self.listed).clone();
                if let Some(listed) = listed.filter(|listed| listed.track == pick.track) {
                    self.follow_listing(&listed.track, listed.queued, listed.upcoming)
                        .await;
                }
            }
        }
    }

    /// Opens the player for a pick that was followed here.
    fn followed(&self, pick: Result<()>) {
        match pick {
            Ok(()) => self.show_player(),
            Err(error) => log::warn!("connect: cannot follow a pick on Soloist: {error:#}"),
        }
    }

    /// A song's radio, the song first, as Spotify's "Go to song radio" plays it, or that of a whole
    /// `album:<id>`, `playlist:<id>` or `artist:<id>`. It is a playlist of Spotify's, kept in `radios` so
    /// it plays as one.
    async fn radio(&self, id: &str) -> Result<Vec<Track>> {
        let (seed, of) = match id.split_once(':') {
            Some(("album", of)) => (Some(RadioSeed::Album), of),
            Some(("playlist", of)) => (Some(RadioSeed::Playlist), of),
            Some(("artist", of)) => (Some(RadioSeed::Artist), of),
            _ => (None, id),
        };
        let playlist = self.api.radio_playlist(seed, of).await?;
        let mut list = match (&playlist, seed) {
            (Some(playlist), _) => self.api.playlist_tracks(playlist).await?,
            (None, Some(seed)) => self.api.collection_radio(seed, of, None).await?.0,
            (None, None) => self.api.track_radio(of, None).await?.0,
        };
        if let Some(playlist) = playlist {
            log::debug!("radio: {id} is playlist {playlist}");
            let mut radios = locked(&self.radios);
            if radios.len() >= RADIOS {
                radios.clear();
            }
            radios.insert(id.to_owned(), playlist);
        }
        let first = list.first().and_then(|t| t.id.as_deref());
        if seed.is_none() && first != Some(id) {
            list.retain(|t| t.id.as_deref() != Some(id));
            list.insert(0, self.find_track(id).await?);
        }
        Ok(list)
    }

    /// The list the UI was shown for `kind` and `id` while it is kept, else a fresh read.
    async fn list(&self, kind: &str, id: &str) -> Result<Arc<Vec<Track>>> {
        let kept = locked(&self.lists)
            .get(&list_key(kind, id))
            .filter(|(at, _)| at.elapsed() < LIST_KEEP)
            .map(|(_, list)| list.clone());
        match kept {
            Some(list) => Ok(list),
            None => self.fetch_list(kind, id).await,
        }
    }

    /// A list for a page, at once when it is kept: the kept one is answered and, unless it is
    /// fresh, read again in the background; when that read differs, the UIs are told
    /// (`{"list":"<path>"}`, the path the UI asked) to ask again. Nothing kept: a fresh read.
    async fn page_list(self: &Arc<Self>, kind: &'static str, id: &str) -> Result<Arc<Vec<Track>>> {
        let (kept, again) = {
            let key = list_key(kind, id);
            let mut lists = locked(&self.lists);
            match lists
                .get_mut(&key)
                .filter(|(at, _)| lasting(&key) || at.elapsed() < LIST_KEEP)
            {
                None => (None, false),
                Some((at, list)) => {
                    // marked as read now, so a second look meanwhile does not read it again too
                    let again = at.elapsed() >= LIST_FRESH;
                    if again {
                        *at = Instant::now();
                    }
                    (Some(list.clone()), again)
                }
            }
        };
        let Some(kept) = kept else {
            return match self.unshelve(kind, id) {
                // the last run's: answered at once, read again behind, the UIs told if it differs
                Some(stashed) => {
                    self.read_again(kind, id.to_owned(), stashed.clone());
                    Ok(stashed)
                }
                None => self.fetch_list(kind, id).await,
            };
        };
        if again {
            self.read_again(kind, id.to_owned(), kept.clone());
        }
        Ok(kept)
    }

    /// The list the last run stashed for `kind` and `id`, kept from now on as this run's (so a
    /// second look meanwhile does not read it again too) until it is read again.
    fn unshelve(&self, kind: &str, id: &str) -> Option<Arc<Vec<Track>>> {
        let key = list_key(kind, id);
        let stashed = locked(&self.stashed_lists).remove(&key)?;
        locked(&self.lists).insert(key, (Instant::now(), stashed.clone()));
        Some(stashed)
    }

    /// Reads a kept list again in the background; when it differs from `shown`, what the UIs
    /// were answered, they are told (`{"list":"<path>"}`) to ask again.
    fn read_again(self: &Arc<Self>, kind: &'static str, id: String, shown: Arc<Vec<Track>>) {
        let app = self.clone();
        tokio::spawn(async move {
            match app.fetch_list(kind, &id).await {
                Ok(fresh) if !same_tracks(&fresh, &shown) => {
                    let path = match kind {
                        "liked" => "liked".to_owned(),
                        _ => format!("{kind}/{id}"),
                    };
                    log::info!(
                        "serve: {path} changed: {} -> {} songs",
                        shown.len(),
                        fresh.len()
                    );
                    let _ = app.tx.send(serde_json::json!({ "list": path }).to_string());
                }
                Ok(_) => {}
                Err(error) => log::debug!("serve: cannot read {kind} {id} again: {error:#}"),
            }
        });
    }

    /// Keeps the playable tracks of `list` under `key`, dropping lapsed lists and, past `LISTS`,
    /// the oldest one; never Liked Songs (`lasting`).
    fn keep(&self, key: String, list: Vec<Track>) -> Arc<Vec<Track>> {
        let list = Arc::new(playable(list));
        let mut lists = locked(&self.lists);
        lists.retain(|key, (at, _)| lasting(key) || at.elapsed() < LIST_KEEP);
        if lists.len() >= LISTS
            && !lists.contains_key(&key)
            && let Some(oldest) = lists
                .iter()
                .filter(|(key, _)| !lasting(key))
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| key.clone())
        {
            lists.remove(&oldest);
        }
        locked(&self.stashed_lists).remove(&key);
        lists.insert(key, (Instant::now(), list.clone()));
        list
    }

    /// The library's playlists, at once when they are kept: read again in the background unless
    /// fresh, and when that read differs the UIs are told (`{"list":"playlists"}`). Nothing kept:
    /// a fresh read. Either way, playlists without a picture get their mosaics afterwards.
    async fn library(self: &Arc<Self>) -> Result<Arc<Vec<PlaylistDto>>> {
        let Some((kept, again)) = look(&self.library, LIST_FRESH) else {
            let list = self.read_library().await?;
            self.fill_mosaics();
            return Ok(list);
        };
        if again {
            let app = self.clone();
            let shown = kept.clone();
            tokio::spawn(async move { app.library_again(shown).await });
        }
        Ok(kept)
    }

    /// Reads the library's playlists again; when they differ from `shown`, what the UIs were
    /// answered, they are told to ask again.
    async fn library_again(self: &Arc<Self>, shown: Arc<Vec<PlaylistDto>>) {
        match self.read_library().await {
            Ok(fresh) => {
                if shelf_json(&fresh) != shelf_json(&shown) {
                    log::info!("serve: the library changed");
                    let _ = self.tx.send(r#"{"list":"playlists"}"#.to_owned());
                }
                self.fill_mosaics();
            }
            Err(error) => log::debug!("serve: cannot read the library again: {error:#}"),
        }
    }

    fn saves(&self, what: Saves) -> &Mutex<Option<Saved>> {
        match what {
            Saves::Albums => &self.albums,
            Saves::Artists => &self.artists,
        }
    }

    /// The saved albums or followed artists, at once when they are kept, as `library` answers the
    /// playlists.
    async fn saved(self: &Arc<Self>, what: Saves) -> Result<Arc<Vec<SavedDto>>> {
        let Some((kept, again)) = look(self.saves(what), LIST_FRESH) else {
            return self.read_saved(what).await;
        };
        if again {
            let (app, shown) = (self.clone(), kept.clone());
            tokio::spawn(async move { app.saved_again(what, shown).await });
        }
        Ok(kept)
    }

    /// Reads the saved albums or followed artists and keeps them, the latest first.
    async fn read_saved(&self, what: Saves) -> Result<Arc<Vec<SavedDto>>> {
        let mut list: Vec<(Option<i64>, SavedDto)> = match what {
            Saves::Albums => {
                let albums = self.api.saved_albums().await?;
                let albums = albums.into_iter().map(|album| {
                    let saved = SavedDto {
                        id: album.id,
                        name: album.name,
                        artists: album.artists,
                        cover: album.cover,
                    };
                    (album.added_at, saved)
                });
                albums.collect()
            }
            Saves::Artists => {
                let artists = self.api.saved_artists().await?;
                let artists = artists.into_iter().map(|artist| {
                    let saved = SavedDto {
                        id: artist.id,
                        name: artist.name,
                        artists: String::new(),
                        cover: artist.cover,
                    };
                    (artist.added_at, saved)
                });
                artists.collect()
            }
        };
        list.sort_by_key(|(at, _)| std::cmp::Reverse(at.unwrap_or(i64::MIN)));
        let list: Arc<Vec<SavedDto>> = Arc::new(list.into_iter().map(|(_, saved)| saved).collect());
        *locked(self.saves(what)) = Some((Instant::now(), list.clone()));
        Ok(list)
    }

    /// Has them read again after a change made here.
    fn saves_moved(self: &Arc<Self>, what: Saves) {
        let shown = locked(self.saves(what))
            .as_ref()
            .map(|(_, list)| list.clone());
        let app = self.clone();
        tokio::spawn(async move { app.saved_again(what, shown.unwrap_or_default()).await });
    }

    /// Reads them again; when they differ from `shown`, the UIs are told to ask again.
    async fn saved_again(&self, what: Saves, shown: Arc<Vec<SavedDto>>) {
        let path = what.path();
        match self.read_saved(what).await {
            Ok(fresh) if fresh != shown => {
                log::info!(
                    "serve: the saved {path} changed: {} -> {}",
                    shown.len(),
                    fresh.len()
                );
                let _ = self
                    .tx
                    .send(serde_json::json!({ "list": path }).to_string());
            }
            Ok(_) => {}
            Err(error) => log::debug!("serve: cannot read the saved {path} again: {error:#}"),
        }
    }

    /// What the library calls the playlist `id`.
    fn playlist_name(&self, id: &str) -> String {
        locked(&self.library)
            .as_ref()
            .and_then(|(_, shelf)| shelf.iter().find(|p| p.id == id).map(|p| p.name.clone()))
            .unwrap_or_else(|| "this playlist".to_owned())
    }

    /// Has the library read again in a moment, and the playlist that changed in it.
    fn library_moved(&self, playlist: Option<String>) {
        locked(&self.edited)
            .get_or_insert_default()
            .extend(playlist);
        self.editing.notify_one();
    }

    /// Reads again what Spotify says was changed, here or in another app: the playlists that are
    /// kept, and the library, whose cards count their songs. The UIs are told of what differs, so a
    /// page that is up is drawn again. What plays from a playlist stays the queue it started as.
    async fn keep_up(self: Arc<Self>) {
        loop {
            self.editing.notified().await;
            tokio::time::sleep(CHANGE_SETTLE).await;
            let Some(edited) = locked(&self.edited).take() else {
                continue; // read with the change before
            };
            for id in edited {
                let kept = locked(&self.lists)
                    .get(&list_key("playlist", &id))
                    .map(|(_, list)| list.clone());
                match kept {
                    Some(shown) => self.read_again("playlist", id, shown),
                    // a UI may still have it from before it went here
                    None => {
                        let path = format!("playlist/{id}");
                        let _ = self
                            .tx
                            .send(serde_json::json!({ "list": path }).to_string());
                    }
                }
            }
            let shown = locked(&self.library).as_ref().map(|(_, list)| list.clone());
            if let Some(shown) = shown {
                self.library_again(shown).await;
            }
            for what in [Saves::Albums, Saves::Artists] {
                let shown = locked(self.saves(what))
                    .as_ref()
                    .map(|(_, list)| list.clone());
                if let Some(shown) = shown {
                    self.saved_again(what, shown).await;
                }
            }
        }
    }

    /// Reads the library's playlists and keeps them. What a read could not tell comes from the
    /// list kept before: an owner Spotify answered only by account id, a mosaic.
    async fn read_library(&self) -> Result<Arc<Vec<PlaylistDto>>> {
        let fresh = self.api.playlists().await?;
        let before = locked(&self.library).as_ref().map(|(_, list)| list.clone());
        let known: HashMap<&str, &PlaylistDto> = before
            .iter()
            .flat_map(|list| list.iter())
            .map(|p| (p.id.as_str(), p))
            .collect();
        let list: Vec<PlaylistDto> = fresh
            .iter()
            .map(|p| {
                let mut p = playlist(p);
                if let Some(old) = known.get(p.id.as_str()) {
                    if !p.named && old.named {
                        p.owner = old.owner.clone();
                        p.named = true;
                    }
                    if p.cover.is_none() {
                        p.covers = old.covers.clone();
                    }
                }
                p
            })
            .collect();
        let list = Arc::new(list);
        *locked(&self.library) = Some((Instant::now(), list.clone()));
        Ok(list)
    }

    /// Draws the mosaic of every kept playlist without a picture (the covers of its first
    /// albums), one playlist after another in the background, then tells the UIs the library
    /// changed. Only one round runs at a time.
    fn fill_mosaics(self: &Arc<Self>) {
        if self.mosaics.swap(true, Ordering::AcqRel) {
            return;
        }
        let app = self.clone();
        tokio::spawn(async move {
            let missing: Vec<String> = locked(&app.library)
                .as_ref()
                .map(|(_, list)| {
                    list.iter()
                        .filter(|p| p.cover.is_none() && p.covers.is_empty() && p.track_count > 0)
                        .map(|p| p.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            let mut found = HashMap::new();
            for id in missing {
                match app.api.playlist_covers(&id, MOSAIC).await {
                    Ok(covers) if !covers.is_empty() => {
                        found.insert(id, covers);
                    }
                    Ok(_) => {}
                    Err(error) => log::debug!("serve: no mosaic for {id}: {error:#}"),
                }
            }
            if !found.is_empty() {
                let drawn = found.len();
                if let Some((_, list)) = locked(&app.library).as_mut() {
                    let mut next = (**list).clone();
                    for p in &mut next {
                        if let Some(covers) = found.remove(&p.id) {
                            p.covers = covers;
                        }
                    }
                    *list = Arc::new(next);
                }
                log::info!("serve: drew {drawn} playlist mosaics");
                let _ = app.tx.send(r#"{"list":"playlists"}"#.to_owned());
            }
            app.mosaics.store(false, Ordering::Release);
        });
    }

    /// Liked Songs changed (a like or an unlike): the kept list is read again in the background
    /// and answered meanwhile, so the next look at it stays instant and is drawn again once the
    /// new list is in.
    fn forget_liked(self: &Arc<Self>) {
        let kept = locked(&self.lists)
            .get(&list_key("liked", ""))
            .map(|(_, list)| list.clone());
        match kept {
            Some(shown) => self.read_again("liked", String::new(), shown),
            None => {
                let app = self.clone();
                tokio::spawn(async move {
                    if let Err(error) = app.fetch_list("liked", "").await {
                        log::debug!("serve: cannot read Liked Songs again: {error:#}");
                    }
                });
            }
        }
    }

    // ---------- Spotify Connect: what the account's other apps ask of this device ----------

    async fn on_connect(self: &Arc<Self>, event: Event) {
        match event {
            Event::Command(command) => self.remote(command).await,
            Event::Jam(jam) => {
                let members = jam.as_ref().map(jam_members).filter(|m| !m.is_empty());
                log::info!(
                    "connect: jam with {} people",
                    members.as_ref().map_or(0, Vec::len)
                );
                let mut inner = self.lock();
                // the end of the one before can come in just after the start of the next
                let ended = jam.is_none()
                    && inner
                        .jam
                        .started
                        .is_some_and(|at| at.elapsed() > JAM_OVERLAP);
                if ended {
                    inner.jam.started = None;
                }
                inner.jam.link = jam.and_then(|jam| jam.link);
                inner.status.jam = members;
                show_jam_link(&mut inner);
                self.publish(&inner);
            }
            Event::JamFailed => {
                let mut inner = self.lock();
                inner.jam.started = None;
                show_jam_link(&mut inner);
                self.publish(&inner);
                drop(inner);
                self.toast("Could not start a Jam");
            }
            Event::LeaveFailed => self.toast("Could not end the Jam"),
            Event::Liked { track, liked } => {
                self.forget_liked();
                {
                    let mut saved = locked(&self.saved);
                    if liked {
                        saved.insert(track.clone());
                    } else {
                        saved.remove(&track);
                    }
                }
                let mut inner = self.lock();
                let here =
                    inner.status.track.as_ref().map(|t| t.id.as_str()) == Some(track.as_str());
                if here {
                    inner.status.liked = liked;
                }
                let remote = inner
                    .remote
                    .as_mut()
                    .filter(|r| r.track_id() == Some(track.as_str()));
                let elsewhere = remote.is_some();
                if let Some(remote) = remote {
                    remote.liked = liked;
                }
                if here || elsewhere {
                    self.publish(&inner);
                }
            }
            Event::Roster(roster) => self.on_roster(roster).await,
            Event::PlaylistChanged(id) => {
                self.library_moved(Some(id));
            }
            Event::LibraryChanged => self.library_moved(None),
            _ => {}
        }
    }

    async fn remote(self: &Arc<Self>, command: Command) {
        log::info!("connect: {}", command_name(&command));
        match command {
            Command::Play => {
                let resumed_here = !std::mem::replace(&mut self.lock().claimed, true);
                if let Err(error) = self.resume() {
                    log::warn!("connect: play: {error:#}");
                }
                if resumed_here {
                    self.show_player();
                }
            }
            Command::Pause => self.halt(),
            Command::Next => self
                .step(true)
                .unwrap_or_else(|e| log::warn!("connect: next: {e:#}")),
            Command::Previous => self
                .step(false)
                .unwrap_or_else(|e| log::warn!("connect: previous: {e:#}")),
            Command::Seek(at) => self.player.seek(at),
            // the TV's own volume is not Spotify's to move: the app's slider stays where it was put
            Command::Volume(level) if self.tv_volume.as_ref().is_some_and(TvVolume::adjustable) => {
                let mut inner = self.lock();
                inner.listed_volume = Some(level.clamp(0.0, 1.0));
                self.publish(&inner);
            }
            Command::Volume(level) => {
                self.set_volume(level);
            }
            Command::Shuffle(on) => self.set_shuffle(on),
            Command::Repeat(mode) => self.set_repeat(Repeat::from_remote(mode)),
            Command::Enqueue { id, .. } => match self.find_track(&id).await {
                Ok(track) => self.enqueue(track, false),
                Err(error) => log::warn!("connect: cannot queue {id}: {error:#}"),
            },
            // Soloist refused a start asked below (`start_on_soloist`), which comes back as one to
            // play here; the soloist crate plays the track on its own by then
            Command::Start(start)
                if locked(&self.sent_start)
                    .as_ref()
                    .is_some_and(|(track, at)| {
                        at.elapsed() < SENT_START
                            && start.state.track.as_ref().map(|t| &t.id) == Some(track)
                    }) =>
            {
                log::warn!("connect: Soloist did not take a start inside its collection");
            }
            Command::Start(start) => {
                let turn = self.start_turn.fetch_add(1, Ordering::AcqRel) + 1;
                if let Err(error) = self.remote_start(start.clone()).await {
                    // seen right after a restart: none of the tracks could be read
                    log::warn!("connect: cannot start what was asked ({error:#}), trying again");
                    tokio::spawn(self.clone().start_again(start, turn));
                }
            }
            Command::SetQueue { upcoming } => {
                let ids: Vec<String> = upcoming.iter().map(|t| t.id.clone()).collect();
                let tracks = self.resolve(ids).await;
                let mut inner = self.lock();
                let keep = (inner.index + 1).min(inner.queue.len());
                inner.queue.truncate(keep);
                inner.queue.extend(tracks);
                inner.queued = 0;
                inner.radio = 0;
                inner.status.queue_len = inner.queue.len();
                self.publish(&inner);
                self.line_up(&inner);
            }
            Command::Released => {
                // another device took playback over: stop here and stop reporting; with Soloist
                // the device that took over is (as far as can be told) Soloist starting to play
                // what this one asked for, so the music goes on
                if !self.soloist {
                    self.halt();
                }
                let mut inner = self.lock();
                inner.claimed = false;
                self.publish(&inner);
            }
        }
    }

    /// Tries a Spotify Connect start that failed again after each of `START_RETRIES`, off the
    /// Connect loop, so the phone's other commands are not held up. It gives up once a later start
    /// came, a play started here, or another device plays, which it would otherwise take over.
    async fn start_again(self: Arc<Self>, start: Start, turn: u64) {
        let asked = Instant::now();
        for (attempt, wait) in START_RETRIES.iter().enumerate() {
            tokio::time::sleep(*wait).await;
            let superseded = self.start_turn.load(Ordering::Acquire) != turn || {
                let inner = self.lock();
                inner.remote.is_some() || inner.local_at.is_some_and(|at| at > asked)
            };
            if superseded {
                return log::info!("connect: a start not tried again, something else plays now");
            }
            match self.remote_start(start.clone()).await {
                Ok(()) => {
                    return log::info!("connect: started what was asked on try {}", attempt + 2);
                }
                Err(error) => log::warn!(
                    "connect: cannot start what was asked on try {}: {error:#}",
                    attempt + 2
                ),
            }
        }
    }

    /// Playback handed to this device, or a collection started on it from another app.
    async fn remote_start(&self, start: Start) -> Result<()> {
        let state = start.state.clone();
        let wanted = state.track.as_ref().map(|t| t.id.clone());
        if !start.restart {
            // a queue edit only: keep what plays, take the new order after it
            let ids: Vec<String> = state.upcoming.iter().map(|t| t.id.clone()).collect();
            let tracks = self.resolve(ids).await;
            let mut inner = self.lock();
            let keep = (inner.index + 1).min(inner.queue.len());
            inner.queue.truncate(keep);
            inner.queue.extend(tracks);
            inner.radio = 0;
            inner.status.queue_len = inner.queue.len();
            self.publish(&inner);
            return Ok(());
        }
        let listed = match &state.context {
            Some(Collection::Album(id)) => self.api.album_tracks(id).await.unwrap_or_default(),
            Some(Collection::Playlist(id)) => {
                self.api.playlist_tracks(id).await.unwrap_or_default()
            }
            Some(Collection::Saved) => liked_newest_first(self.api.as_ref())
                .await
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let listed = playable(listed);
        let found = state
            .index
            .filter(|at| listed.get(*at).is_some_and(|t| t.id == wanted))
            .or_else(|| listed.iter().position(|t| t.id == wanted));
        let (queue, original, index, context) = match found {
            Some(index) if !start.preserve_queue => {
                let mut queue = listed.clone();
                if state.shuffle == Some(true) {
                    fastrand::shuffle(&mut queue[index + 1..]);
                }
                (queue, listed, index, state.context.clone())
            }
            _ => {
                // the order the other app had: recent tracks, the track, what comes next
                let previous: Vec<String> = state
                    .previous
                    .iter()
                    .rev()
                    .take(10)
                    .rev()
                    .map(|t| t.id.clone())
                    .collect();
                let ids: Vec<String> = previous
                    .iter()
                    .cloned()
                    .chain(wanted.clone())
                    .chain(state.upcoming.iter().take(60).map(|t| t.id.clone()))
                    .collect();
                let tracks = self.resolve(ids).await;
                let index = tracks.iter().position(|t| t.id == wanted).unwrap_or(0);
                (tracks.clone(), tracks, index, state.context.clone())
            }
        };
        if queue.is_empty() {
            return Err(anyhow!("none of the tracks could be read"));
        }
        let mut inner = self.lock();
        inner.queue = queue;
        inner.original = original;
        inner.index = index;
        inner.queued = 0;
        inner.radio = 0;
        inner.extra.clear();
        inner.theirs.clear();
        inner.handed = false;
        inner.context = context;
        inner.foreign = None;
        inner.claimed = true;
        Self::play_here(&mut inner);
        if let Some(shuffle) = state.shuffle {
            inner.shuffle = shuffle;
            inner.status.shuffle = shuffle;
        }
        if let Some(repeat) = state.repeat {
            inner.repeat = Repeat::from_remote(repeat);
            inner.status.repeat = inner.repeat.as_str();
        }
        // with the TV's own volume, a transfer keeps the TV where it is (it may say 100%)
        if self.tv_volume.is_none() {
            inner.status.volume = state.volume.clamp(0.0, 1.0);
            self.player.set_gain(inner.status.volume);
        }
        self.load_at(&mut inner, state.live_position(), state.playing)?;
        drop(inner);
        if state.playing {
            self.show_player();
        }
        Ok(())
    }

    /// The tracks `ids`, in order, leaving out the ones that cannot be read or played. What is not
    /// known here is read from Spotify in one request.
    async fn resolve(&self, ids: Vec<String>) -> Vec<Track> {
        let mut known = self.known(&ids);
        let missing: Vec<String> = ids
            .iter()
            .filter(|id| !known.contains_key(*id))
            .cloned()
            .collect();
        if !missing.is_empty() {
            match self.api.tracks(&missing).await {
                Ok(tracks) => {
                    self.remember(&tracks);
                    known.extend(tracks.into_iter().filter_map(|t| Some((t.id.clone()?, t))));
                }
                Err(error) => log::warn!("serve: cannot read {} songs: {error:#}", missing.len()),
            }
        }
        playable(ids.iter().filter_map(|id| known.get(id).cloned()).collect())
    }

    /// Asks every lyrics source at once and keeps the best sheet, as Sonora ranks them. That a song
    /// has none is kept only when every source said so, not when one could not be reached.
    async fn lyrics_for(&self, track: &Track) -> Arc<LyricsDto> {
        let id = track.id.clone().unwrap_or_default();
        if let Some((_, found)) = locked(&self.lyrics_cache).get(&id) {
            return found.clone();
        }
        let query = LyricsQuery {
            title: track.name.clone(),
            artist: track.artists.clone(),
            album: (!track.album.is_empty()).then(|| track.album.clone()),
            duration: track.duration,
            track: Some(TrackKey {
                provider: "spotify",
                id: id.clone(),
            }),
        };
        let mut asks = tokio::task::JoinSet::new();
        for source in &self.lyric_sources {
            let source = source.clone();
            let query = query.clone();
            asks.spawn(
                async move { tokio::time::timeout(LYRICS_TIMEOUT, source.search(&query)).await },
            );
        }
        let mut hits = Vec::new();
        let mut silent = 0;
        while let Some(answer) = asks.join_next().await {
            silent += 1;
            match answer {
                Ok(Ok(Ok(found))) => {
                    silent -= 1;
                    hits.extend(found);
                }
                Ok(Ok(Err(error))) => log::debug!("serve: a lyrics source failed: {error:#}"),
                Ok(Err(_)) => log::debug!("serve: a lyrics source timed out"),
                Err(error) => log::debug!("serve: a lyrics task failed: {error}"),
            }
        }
        let priority: Vec<String> = LYRICS_PRIORITY.iter().map(|s| (*s).to_owned()).collect();
        let ranked = logic::lyrics::ordered(&query, hits, &priority, true);
        let shown = crate::sheets::aligned(&ranked);
        let mut sheet = lyrics_dto(&id, shown.as_ref());
        if shown.is_none() && silent > 0 {
            log::info!(
                "serve: no lyrics of {}, {silent} sources did not answer",
                track.name
            );
            sheet.again = true;
            return Arc::new(sheet);
        }
        let sheet = Arc::new(sheet);
        let mut kept = locked(&self.lyrics_cache);
        if kept.len() >= LYRICS_KEPT
            && let Some(oldest) = kept
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(id, _)| id.clone())
        {
            kept.remove(&oldest);
        }
        kept.insert(id, (Instant::now(), sheet.clone()));
        sheet
    }

    /// The home feed, at once when it is kept (read again in the background once it is
    /// `HOME_FRESH` old; the UI gets the new one the next time it starts), else a fresh read.
    async fn home(self: &Arc<Self>) -> Result<Arc<Vec<SectionDto>>> {
        let Some((kept, again)) = look(&self.home, HOME_FRESH) else {
            let Some(stashed) = locked(&self.stashed_home).clone() else {
                return self.read_home().await;
            };
            // the read goes on with the read-ahead's, should this look give up on it
            return match tokio::time::timeout(HOME_WAIT, self.read_home()).await {
                Ok(Ok(fresh)) => Ok(fresh),
                Ok(Err(error)) => {
                    log::warn!(
                        "serve: cannot read the home feed, answering the last run's: {error:#}"
                    );
                    Ok(stashed)
                }
                Err(_) => {
                    log::info!("serve: the home feed is slow to come, answering the last run's");
                    Ok(stashed)
                }
            };
        };
        if again {
            let app = self.clone();
            tokio::spawn(async move {
                if let Err(error) = app.read_home().await {
                    log::debug!("serve: cannot read the home feed again: {error:#}");
                }
            });
        }
        Ok(kept)
    }

    /// Reads the home feed and keeps it, or waits for the read under way and takes its answer.
    async fn read_home(&self) -> Result<Arc<Vec<SectionDto>>> {
        let asked = Instant::now();
        let _reading = self.home_reading.lock().await;
        if let Some((at, kept)) = locked(&self.home).as_ref()
            && *at >= asked
        {
            return Ok(kept.clone());
        }
        let feed = self.api.home().await?;
        let sections = Arc::new(sections(&feed.sections));
        *locked(&self.home) = Some((Instant::now(), sections.clone()));
        Ok(sections)
    }

    /// Spotify's browse categories, at once when they are kept (read again in the background
    /// once they are `GENRES_FRESH` old), else a fresh read.
    async fn genres(self: &Arc<Self>) -> Result<Arc<Vec<ItemDto>>> {
        let Some((kept, again)) = look(&self.genres, GENRES_FRESH) else {
            return self.read_genres().await;
        };
        if again {
            let app = self.clone();
            tokio::spawn(async move {
                if let Err(error) = app.read_genres().await {
                    log::debug!("serve: cannot read the genres again: {error:#}");
                }
            });
        }
        Ok(kept)
    }

    /// Reads the browse categories and keeps them. An empty answer is not kept, so the next
    /// look asks again.
    async fn read_genres(&self) -> Result<Arc<Vec<ItemDto>>> {
        let asked = Instant::now();
        let _reading = self.genres_reading.lock().await;
        if let Some((at, kept)) = locked(&self.genres).as_ref()
            && *at >= asked
        {
            return Ok(kept.clone());
        }
        let list: Vec<ItemDto> = self
            .api
            .genres()
            .await?
            .into_iter()
            .filter_map(|genre| item(&GenreItem::Genre(genre)))
            .collect();
        let list = Arc::new(list);
        if !list.is_empty() {
            *locked(&self.genres) = Some((Instant::now(), list.clone()));
        }
        Ok(list)
    }

    /// A genre's page, from what was read in the last `GENRE_FRESH`, else read now.
    async fn genre(&self, id: &str) -> Result<Arc<GenreDto>> {
        if let Some((at, page)) = locked(&self.genre_pages).get(id)
            && at.elapsed() < GENRE_FRESH
        {
            return Ok(page.clone());
        }
        let detail = self.api.genre(id).await?;
        let page = Arc::new(GenreDto {
            name: detail.name,
            sections: sections(&detail.sections),
        });
        let mut kept = locked(&self.genre_pages);
        if kept.len() >= GENRES_KEPT
            && !kept.contains_key(id)
            && let Some(oldest) = kept
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(id, _)| id.clone())
        {
            kept.remove(&oldest);
        }
        kept.insert(id.to_owned(), (Instant::now(), page.clone()));
        Ok(page)
    }

    /// Mareea came on screen or left it. Left for `LEAVE_GRACE`, the music stops and
    /// sonorad ends (`quit`): nothing of the app goes on once it is gone. The
    /// screen saver over it is not a leave, so the music goes on under it until another app comes.
    fn ui_seen(self: &Arc<Self>, shown: bool) {
        let turn = self.ui_turn.fetch_add(1, Ordering::AcqRel) + 1;
        self.ui_away.store(!shown, Ordering::Release);
        self.ui_covered.store(false, Ordering::Release);
        if shown {
            log::info!("ui: Mareea is on screen");
            return;
        }
        log::info!("ui: Mareea left the screen");
        let app = self.clone();
        tokio::spawn(async move {
            let mut wait = LEAVE_GRACE;
            let front = loop {
                tokio::time::sleep(wait).await;
                if app.ui_turn.load(Ordering::Acquire) != turn {
                    return;
                }
                let front = front_app().await.unwrap_or_default();
                if front == APP {
                    return log::info!("ui: Mareea is in front again");
                }
                if front != SCREEN_SAVER_APP {
                    app.ui_covered.store(false, Ordering::Release);
                    break front;
                }
                // looked at again, as another app can come after the screen saver
                if !app.ui_covered.swap(true, Ordering::AcqRel) {
                    log::info!("ui: the screen saver is over Mareea, the music goes on");
                }
                wait = COVERED_LOOK;
            };
            let front = match front.is_empty() {
                true => "nothing".to_owned(),
                false => front,
            };
            app.quit(&format!("Mareea left the screen for {front}"))
                .await;
        });
    }

    /// Ends sonorad once no page of the app has been connected for a while: the app crashed, or
    /// was closed without saying so. A page on another device on the network counts too.
    async fn stay_with_app(self: Arc<Self>) {
        let mut alone = Some(Instant::now());
        let mut patience = FIRST_CONNECT;
        loop {
            tokio::time::sleep(ALONE_LOOK).await;
            if self.tx.receiver_count() > 0 {
                alone = None;
                patience = ALONE_AFTER;
                continue;
            }
            let since = *alone.get_or_insert_with(Instant::now);
            if since.elapsed() >= patience {
                return self.quit("no page of Mareea is connected").await;
            }
        }
    }

    /// Stops what plays on the TV, takes this device off the account's device list, closes the
    /// app if it still runs and ends sonorad with 0, which `bin/start.sh` takes as the end:
    /// Soloist ends with it and the script stops its PulseAudio. What another device plays goes
    /// on. Only the first call does anything.
    /// Takes what the last run stashed, when it was this account's: the home feed and the track
    /// lists aside, for a UI to get at once while they are read again (`home`, `page_list`); the
    /// rest as if this run had read it, which the read-ahead then reads again; the liked songs'
    /// hearts from the stashed Liked Songs until then.
    fn unstash(&self, found: crate::stash::Found<Stash>) {
        if found.account != self.me.id {
            log::info!("stash: the last run's is another account's, left unread");
            return;
        }
        let Stash {
            home,
            genres,
            library,
            albums,
            artists,
            lists,
            lyrics,
        } = found.stash;
        let now = Instant::now();
        let counts = format!(
            "home {}, {} genres, {} playlists, {} albums, {} artists, {} lists, {} lyrics",
            home.is_some(),
            genres.as_ref().map_or(0, |g| g.len()),
            library.as_ref().map_or(0, |l| l.len()),
            albums.as_ref().map_or(0, |a| a.len()),
            artists.as_ref().map_or(0, |a| a.len()),
            lists.len(),
            lyrics.len(),
        );
        *locked(&self.stashed_home) = home;
        *locked(&self.genres) = genres.map(|genres| (now, genres));
        *locked(&self.library) = library.map(|library| (now, library));
        *locked(&self.albums) = albums.map(|albums| (now, albums));
        *locked(&self.artists) = artists.map(|artists| (now, artists));
        {
            let mut stashed = locked(&self.stashed_lists);
            for (key, list) in lists.into_iter().filter(|(key, _)| stashable(key)) {
                if key == list_key("liked", "") {
                    *locked(&self.saved) = list.iter().filter_map(|t| t.id.clone()).collect();
                }
                stashed.insert(key, list);
            }
        }
        {
            // the latest first: each a moment older than the one before, for the oldest to go first
            let mut kept = locked(&self.lyrics_cache);
            for (age, sheet) in lyrics.into_iter().take(LYRICS_KEPT).enumerate() {
                let at = now
                    .checked_sub(Duration::from_millis(age as u64))
                    .unwrap_or(now);
                kept.insert(sheet.id.clone(), (at, sheet));
            }
        }
        log::info!(
            "stash: took the last run's, {} min old, {} kB read in {} ms: {counts}",
            found.age.as_secs() / 60,
            found.bytes / 1024,
            found.took.as_millis(),
        );
    }

    /// What this run has read, for the next one: the latest of each, Liked Songs and then the lists
    /// and the lyrics read lately, as many as are kept.
    fn stash(&self) -> Stash {
        let home = locked(&self.home)
            .as_ref()
            .map(|(_, home)| home.clone())
            .or_else(|| locked(&self.stashed_home).clone());
        let mut read: Vec<(Instant, String, Arc<Vec<Track>>)> = locked(&self.lists)
            .iter()
            .filter(|(key, _)| stashable(key))
            .map(|(key, (at, list))| (*at, key.clone(), list.clone()))
            .collect();
        // Liked Songs first, however old (`lasting`), then the latest read
        read.sort_by_key(|(at, key, _)| (!lasting(key), std::cmp::Reverse(*at)));
        let mut lists: Vec<(String, Arc<Vec<Track>>)> =
            read.into_iter().map(|(_, key, list)| (key, list)).collect();
        for (key, list) in locked(&self.stashed_lists).iter() {
            if !lists.iter().any(|(read, _)| read == key) {
                lists.push((key.clone(), list.clone()));
            }
        }
        lists.truncate(LISTS);
        let mut lyrics: Vec<Sheet> = locked(&self.lyrics_cache).values().cloned().collect();
        lyrics.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        Stash {
            home,
            genres: locked(&self.genres).as_ref().map(|(_, g)| g.clone()),
            library: locked(&self.library).as_ref().map(|(_, l)| l.clone()),
            albums: locked(&self.albums).as_ref().map(|(_, a)| a.clone()),
            artists: locked(&self.artists).as_ref().map(|(_, a)| a.clone()),
            lists,
            lyrics: lyrics
                .into_iter()
                .take(LYRICS_KEPT)
                .map(|(_, sheet)| sheet)
                .collect(),
        }
    }

    /// Writes the stash for the next run, unless it is the one written last; one write at a time.
    async fn stash_now(self: &Arc<Self>, why: &'static str) {
        let app = self.clone();
        let writing = tokio::task::spawn_blocking(move || {
            let _one = locked(&app.stashing);
            let began = Instant::now();
            let stash = app.stash();
            crate::stash::write(&app.me.id, &stash).map(|size| (size, began.elapsed()))
        });
        match writing.await {
            Ok(Ok((Some(size), took))) => log::info!(
                "stash: kept what was read ({why}), {} kB in {} ms",
                size / 1024,
                took.as_millis()
            ),
            Ok(Ok((None, _))) => log::debug!("stash: nothing new to keep ({why})"),
            Ok(Err(error)) => log::warn!("stash: {error:#}"),
            Err(error) => log::warn!("stash: the write failed: {error}"),
        }
    }

    /// Stashes every `STASH_EVERY` what changed, for a TV switched off with the app open.
    async fn stash_every(self: Arc<Self>) {
        loop {
            tokio::time::sleep(STASH_EVERY).await;
            self.stash_now("every few minutes").await;
        }
    }

    /// Lists this device in Spotify's apps, or takes it off the list.
    fn list_in_connect(&self, on: bool) {
        if let Some(link) = &self.link {
            link.send(Request::Enable(on));
        }
    }

    /// Waits for the TV to be picked for lossless. This device leaves Spotify's list meanwhile, as
    /// Soloist goes by the same name and the wrong one of the two would be picked.
    fn pair_lossless(self: &Arc<Self>) -> Result<()> {
        let app = self.clone();
        self.lossless.pair(self.me.id.clone(), move |paired| {
            if paired {
                tokio::spawn(app.restart("lossless is set up"));
            } else {
                app.list_in_connect(true);
            }
        })?;
        self.list_in_connect(false);
        Ok(())
    }

    /// Ends sonorad as `quit` does, but with `RESTART`, on which `bin/start.sh` starts it again at
    /// once with the app still open: for what is only looked at when it starts.
    async fn restart(self: Arc<Self>, why: &'static str) {
        if self.quitting.swap(true, Ordering::AcqRel) {
            return;
        }
        log::info!("serve: {why}, starting over");
        self.halt();
        self.list_in_connect(false);
        self.stash_now("before starting over").await;
        tokio::time::sleep(QUIT_FLUSH).await;
        std::process::exit(RESTART);
    }

    async fn quit(self: Arc<Self>, why: &str) {
        if self.quitting.swap(true, Ordering::AcqRel) {
            return;
        }
        log::info!("serve: {why}, stopping the music and ending");
        self.halt();
        if let Some(link) = &self.link {
            link.send(Request::Enable(false));
        }
        let app = self.clone();
        let stashing = tokio::spawn(async move { app.stash_now("at the end").await });
        tokio::time::sleep(QUIT_FLUSH).await;
        if tokio::time::timeout(STASH_WAIT, stashing).await.is_err() {
            log::warn!("stash: writing it took too long, the next run reads the one before");
        }
        // the next launch then starts sonorad again, where a page kept in the background would not
        close_app().await;
        if self.soloist {
            let trim = tokio::task::spawn_blocking(|| soloist::trim_cache(0));
            if tokio::time::timeout(QUIT_TRIM, trim).await.is_err() {
                log::warn!(
                    "serve: trimming Soloist's cached songs took too long, left for next time"
                );
            }
        }
        log::info!("serve: ended");
        std::process::exit(0);
    }
}

/// The status as the UI gets it: what is stored plus the track that comes next.
fn view(inner: &Inner) -> Status {
    let mut status = inner.status.clone();
    status.next = upcoming(inner).map(dto);
    status.sleep = inner.sleep.map(|sleep| SleepDto {
        left_ms: match sleep {
            Sleep::At(at) => ms(at.saturating_duration_since(Instant::now())),
            Sleep::Song(_) => 0,
        },
    });
    let mut hasher = DefaultHasher::new();
    if let Some(remote) = &inner.remote {
        remote.show(&mut status);
        remote
            .state
            .upcoming
            .iter()
            .for_each(|t| t.id.hash(&mut hasher));
    } else {
        let next = inner.queue.iter().skip(inner.index + 1);
        next.take(QUEUE_SHOWN).for_each(|t| t.id.hash(&mut hasher));
    }
    status.order = hasher.finish() as u32;
    status
}

/// Whether `context`, as Spotify names it, is what the queue plays in.
fn plays_in(inner: &Inner, context: &str) -> bool {
    let ours = match &inner.context {
        Some(Collection::Playlist(id)) => context.strip_prefix("spotify:playlist:") == Some(id),
        Some(Collection::Album(id)) => context.strip_prefix("spotify:album:") == Some(id),
        Some(Collection::Saved) => is_saved(context),
        _ => false,
    };
    ours || inner.foreign.as_deref() == Some(context)
}

/// Whether Spotify means Liked Songs by `context`: all of them, not those of one artist
/// (`...:collection:artist:<id>`).
fn is_saved(context: &str) -> bool {
    context.ends_with(":collection") || context.ends_with(":collection:tracks")
}

/// Where `track` is in `list`: at `index`, where the UI saw it, or else the closest to there.
fn place_of(list: &[Track], index: usize, track: &str) -> Option<usize> {
    (0..list.len())
        .filter(|at| list[*at].id.as_deref() == Some(track))
        .min_by_key(|at| at.abs_diff(index))
}

/// Where the UI's slider takes the TV's volume from `now`: down as far as asked, up by `SLIDER_LEAP`
/// at most, and never up past `most`.
fn slider_volume(now: f32, asked: f32, most: f32) -> f32 {
    asked.min((now + SLIDER_LEAP).min(most).max(now))
}

/// The settings as a UI hears of them on its socket.
fn settings_json(settings: &Settings) -> String {
    serde_json::json!({ "settings": settings }).to_string()
}

/// The collection the current track plays in, in its own order, so Soloist starts it inside and
/// the account's other apps show what comes next. None for a track queued by hand or added by
/// autoplay. Soloist shuffles and repeats it by itself.
fn within(inner: &Inner) -> Option<&Collection> {
    let id = inner.queue.get(inner.index)?.id.as_ref()?;
    let own = inner.index < inner.queue.len().saturating_sub(inner.radio);
    let follows = own && !inner.extra.contains(id);
    inner.context.as_ref().filter(|_| follows)
}

/// The track that plays after the current one; none on repeat one or at the end of the queue.
fn upcoming(inner: &Inner) -> Option<&Track> {
    if inner.repeat == Repeat::One {
        return None;
    }
    let next = match inner.queue.get(inner.index + 1) {
        Some(track) => track,
        None if inner.repeat == Repeat::All => inner.queue.first()?,
        None => return None,
    };
    let current = inner.queue.get(inner.index).and_then(|t| t.id.as_deref());
    (next.id.as_deref() != current).then_some(next)
}

fn queued(track: &Track) -> Option<QueuedTrack> {
    track.id.clone().map(|id| QueuedTrack::new(id, false))
}

/// What this device tells Spotify Connect about its playback.
fn snapshot(inner: &Inner) -> Option<Snapshot> {
    if inner.status.state == "idle" {
        return None;
    }
    let track = inner.queue.get(inner.index)?;
    let current = queued(track)?;
    let from = inner.index.saturating_sub(10);
    Some(Snapshot {
        track: Some(current),
        previous: inner.queue[from..inner.index]
            .iter()
            .filter_map(queued)
            .collect(),
        upcoming: inner
            .queue
            .iter()
            .skip(inner.index + 1)
            .take(80)
            .filter_map(queued)
            .collect(),
        context: inner.context.clone(),
        index: inner
            .context
            .as_ref()
            .and_then(|_| inner.original.iter().position(|t| t.id == track.id)),
        playing: matches!(inner.status.state, "playing" | "loading"),
        position: Duration::from_millis(inner.status.position_ms),
        duration: Duration::from_millis(inner.status.duration_ms),
        volume: inner.listed_volume.unwrap_or(inner.status.volume),
        shuffle: Some(inner.shuffle),
        repeat: Some(inner.repeat.remote()),
        stamp: Some(SystemTime::now()),
    })
}

/// What the UI calls a kind of device, to pick its icon.
fn kind_name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Computer => "computer",
        DeviceKind::Phone => "phone",
        DeviceKind::Tablet => "tablet",
        DeviceKind::Speaker => "speaker",
        DeviceKind::Tv => "tv",
        DeviceKind::Console => "console",
        DeviceKind::Car => "car",
        DeviceKind::Other => "other",
    }
}

fn command_name(command: &Command) -> &'static str {
    match command {
        Command::Play => "play",
        Command::Pause => "pause",
        Command::Next => "next",
        Command::Previous => "previous",
        Command::Seek(_) => "seek",
        Command::Volume(_) => "volume",
        Command::Shuffle(_) => "shuffle",
        Command::Repeat(_) => "repeat",
        Command::Enqueue { .. } => "enqueue",
        Command::Start(_) => "start",
        Command::SetQueue { .. } => "set queue",
        Command::Released => "released",
    }
}

fn playback_config(gain: f32) -> PlaybackConfig {
    PlaybackConfig {
        normalisation: false,
        gapless: true,
        position_interval: Duration::from_secs(1),
        gain,
        equalizer: EqualizerWriter::new(false, Curve::bands(&[])).reader(),
        transcode: Transcode::default(),
        // lossless through Soloist (once set up: `sonorad soloist`); librespot plays 320 kbps for it
        quality: Quality::Lossless,
        meter: Meter::default(),
        analyzer: Analyzer::default(),
        vault: None,
    }
}

pub fn lyric_sources() -> Vec<Arc<dyn LyricsProvider>> {
    let http = reqwest_client();
    vec![
        Arc::new(spotify::SpotifyLyrics::from_env()),
        Arc::new(lyric_sources::lrcred::LrcRed::new(http.clone())),
        Arc::new(lyric_sources::musixmatch::Musixmatch::new(http.clone())),
        Arc::new(lyric_sources::lrclib::LrcLib::new(http)),
    ]
}

fn reqwest_client() -> reqwest::Client {
    reqwest::Client::new()
}

/// Serves the UI and plays until Mareea is gone. `stashed`: the last run's stash, read
/// beside the sign-in (`read_stash`).
pub async fn run(
    session: ProviderSession,
    stashed: std::thread::JoinHandle<Option<crate::stash::Found<Stash>>>,
) -> Result<()> {
    let (tv_volume, mut tv_levels) = match TvVolume::start() {
        Some((volume, levels)) => (Some(volume), Some(levels)),
        None => (None, None),
    };
    let gain = match tv_volume.is_some() && soloist::ready() {
        true => SOLOIST_GAIN,
        false => 1.0,
    };
    let (player, mut events) = session.playback.start(playback_config(gain));
    let token = crate::guard::Token::load();
    let app = Arc::new(App::new(
        MeDto {
            id: session.profile.id.clone(),
            name: session.profile.display_name.clone(),
        },
        session.api.clone(),
        player,
        tv_volume,
        token.asked(),
        Settings::load(),
        soloist::ready(),
    ));
    if let Some(found) = stashed.join().ok().flatten() {
        app.unstash(found);
    }
    tokio::spawn(app.clone().stash_every());

    // With Soloist and the TV's own volume, a volume the phone sets on Soloist stands there and is
    // not followed. Unfollowed, the crate would put its own back, a command that can reach a phone.
    if app.soloist && app.tv_volume.as_ref().is_some_and(TvVolume::adjustable) {
        soloist::follow_volume(|percent| {
            log::debug!("volume: an app set Soloist to {percent}%, the TV stays where it is");
        });
    }

    // With Soloist, what a phone starts on it (it is the device that plays) is followed here
    // instead of being stopped by the soloist crate.
    if app.soloist {
        let follower = Arc::downgrade(&app);
        soloist::follow_picks(move |pick| {
            let Some(app) = follower.upgrade() else {
                return;
            };
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move { app.follow_pick(pick).await });
            }
        });
    }

    // and what is started here starts in its album, playlist or Liked Songs there
    if app.soloist {
        let starter = Arc::downgrade(&app);
        soloist::start_inside(move |track, context| {
            starter
                .upgrade()
                .is_some_and(|app| app.start_on_soloist(track, context))
        });
    }

    // Shuffle, repeat and the order of a collection are Soloist's, so the TV and the account's
    // apps have the same, whoever changes them. One at a time, in the order they came.
    if app.soloist {
        let (orders, mut ordered) = tokio::sync::mpsc::unbounded_channel();
        soloist::follow_order(move |order| {
            orders.send(order).ok();
        });
        let follower = app.clone();
        tokio::spawn(async move {
            while let Some(order) = ordered.recv().await {
                follower.follow_order(order).await;
            }
        });
        let giver = app.clone();
        tokio::spawn(async move {
            loop {
                giver.handing.notified().await;
                for wait in HAND_ON_AFTER {
                    tokio::time::sleep(wait).await;
                    if !giver.hand_on() {
                        break;
                    }
                }
            }
        });
    }

    if app.soloist {
        tokio::spawn(app.clone().keep_cache_small());
    }
    tokio::spawn(app.clone().forget_asleep());
    tokio::spawn(app.clone().stay_with_app());
    tokio::spawn(app.clone().keep_up());

    let autoplay = app.clone();
    tokio::spawn(async move {
        loop {
            autoplay.moved.notified().await;
            autoplay.top_up().await;
        }
    });

    // Spotify Connect: show up on the account's device list and take its commands
    if let Some(link) = app.link.clone() {
        let name = app.device_name.clone();
        link.send(Request::Rename(Naming::Custom(name.clone())));
        link.send(Request::Enable(true));
        log::info!("connect: on the device list as {name}");
        log::info!(
            "playback: {}",
            match app.soloist {
                true =>
                    "through Spotify's Soloist (lossless; it reports to Spotify Connect itself)",
                false => "through librespot (320 kbps)",
            }
        );
        // with Soloist, it starts now (not at the first song), so the TV is on the list at once,
        // and this device leaves the list while Soloist is on it
        if app.soloist {
            app.player.warm();
            tokio::spawn(app.clone().one_device(link.clone()));
        }
        if let Some(mut events) = link.events() {
            let remote = app.clone();
            tokio::spawn(async move {
                while let Some(event) = events.recv().await {
                    remote.on_connect(event).await;
                }
                start_over("Spotify Connect stopped");
            });
        }
    }

    if let Some(mut levels) = tv_levels.take() {
        let follow = app.clone();
        tokio::spawn(async move {
            while let Some(level) = levels.recv().await {
                follow.on_tv_volume(level);
            }
        });
        log::info!("volume: following the TV's own volume");
    }

    let pump = app.clone();
    tokio::spawn(async move {
        while let Some(event) = events.next().await {
            pump.on_event(event);
        }
        start_over("the playback engine stopped");
    });

    // The home feed first (what a starting UI asks for), then Liked Songs, to show the heart
    // (refreshed only by likes after this) and kept for the page,
    // then the first library playlists, so the first look at each is instant.
    let liked = app.clone();
    tokio::spawn(async move {
        if let Err(error) = liked.read_home().await {
            log::warn!("serve: cannot read the home feed ahead: {error:#}");
        }
        match liked.api.saved_tracks().await {
            Ok(list) => {
                let ids: HashSet<String> = list.iter().filter_map(|t| t.id.clone()).collect();
                log::info!("serve: {} liked songs", ids.len());
                *locked(&liked.saved) = ids;
                {
                    let mut inner = liked.lock();
                    let current = inner.status.track.as_ref().map(|t| t.id.clone());
                    if let Some(id) = current {
                        inner.status.liked = locked(&liked.saved).contains(&id);
                        liked.publish(&inner);
                    }
                }
                // a UI may have Liked Songs from the last run's stash already: told if they differ
                let key = list_key("liked", "");
                let shown = locked(&liked.lists).get(&key).map(|(_, list)| list.clone());
                let fresh = liked.keep(key, newest_first(list));
                if let Some(shown) = shown
                    && !same_tracks(&fresh, &shown)
                {
                    let _ = liked.tx.send(r#"{"list":"liked"}"#.to_owned());
                }
            }
            Err(error) => log::warn!("serve: cannot read liked songs: {error:#}"),
        }
        // the last run's, if it stashed them, which a UI may have been answered already
        let shown = locked(&liked.library)
            .as_ref()
            .map(|(_, list)| list.clone());
        let library = match liked.read_library().await {
            Ok(library) => library,
            Err(error) => {
                log::warn!("serve: cannot read the library to read ahead: {error:#}");
                return;
            }
        };
        if let Some(shown) = shown
            && shelf_json(&shown) != shelf_json(&library)
        {
            log::info!("serve: the library changed since the last run");
            let _ = liked.tx.send(r#"{"list":"playlists"}"#.to_owned());
        }
        let mut read = 0;
        for list in library.iter().take(WARM_PLAYLISTS) {
            match liked.fetch_list("playlist", &list.id).await {
                Ok(_) => read += 1,
                Err(error) => log::debug!("serve: cannot read ahead {}: {error:#}", list.id),
            }
        }
        log::info!("serve: read ahead Liked Songs and {read} playlists");
        liked.fill_mosaics();
        match liked.read_genres().await {
            Ok(genres) => log::info!("serve: read ahead {} genres", genres.len()),
            Err(error) => log::warn!("serve: cannot read the genres ahead: {error:#}"),
        }
        for what in [Saves::Albums, Saves::Artists] {
            let path = what.path();
            let shown = locked(liked.saves(what))
                .as_ref()
                .map(|(_, list)| list.clone());
            match liked.read_saved(what).await {
                Ok(list) => {
                    log::info!("serve: read ahead {} saved {path}", list.len());
                    if shown.is_some_and(|shown| shown != list) {
                        let _ = liked
                            .tx
                            .send(serde_json::json!({ "list": path }).to_string());
                    }
                }
                Err(error) => log::warn!("serve: cannot read the saved {path} ahead: {error:#}"),
            }
        }
        liked.stash_now("after the read-ahead").await;
    });

    let router = routes(app, token);
    let bind = bind_address();
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    println!("sonorad: listening on http://{bind}");
    log::info!(
        "serve: answering {} ms after the start, Spotify's sign-in included",
        since_start()
    );
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}

/// The API and the UI's files, for those `guard` lets in.
fn routes(app: Arc<App>, token: crate::guard::Token) -> Router {
    Router::new()
        .route("/api/me", get(me))
        .route("/api/home", get(home))
        .route("/api/playlists", get(playlists))
        .route("/api/liked", get(liked_tracks))
        .route("/api/state", get(state))
        .route("/api/lyrics", get(get_lyrics))
        .route("/api/playlist/{id}", get(playlist_tracks))
        .route("/api/album/{id}", get(album_tracks))
        .route("/api/album/save", post(album_save))
        .route("/api/albums", get(albums))
        .route("/api/artists", get(artists))
        .route("/api/artist/follow", post(artist_follow))
        .route("/api/jam/start", post(jam_start))
        .route("/api/jam/end", post(jam_end))
        .route("/api/jam/qr", get(jam_qr))
        .route("/api/artist/{id}", get(artist_page))
        .route("/api/search", get(search))
        .route("/api/genres", get(genres))
        .route("/api/genre/{id}", get(genre_page))
        .route("/api/play", post(play))
        .route("/api/pause", post(pause))
        .route("/api/resume", post(resume))
        .route("/api/toggle", post(toggle))
        .route("/api/next", post(next))
        .route("/api/prev", post(prev))
        .route("/api/seek", post(seek))
        .route("/api/volume", post(volume))
        .route("/api/shuffle", post(shuffle))
        .route("/api/repeat", post(repeat))
        .route("/api/here", post(here))
        .route("/api/sleep", post(sleep))
        .route("/api/like", post(like))
        .route("/api/queue", get(queue))
        .route("/api/jump", post(jump))
        .route("/api/queue/add", post(queue_add))
        .route("/api/track/{id}", get(track_info))
        .route("/api/radio/{id}", get(radio_tracks))
        .route("/api/playlist/add", post(playlist_add))
        .route("/api/playlist/remove", post(playlist_remove))
        .route("/api/playlist/new", post(playlist_new))
        .route("/api/debug/control", post(debug_control))
        .route("/api/perf/run", post(perf_run))
        .route("/api/perf", post(perf_report))
        .route("/api/ui", post(ui_seen))
        .route("/api/settings", get(settings).post(settings_set))
        .route("/api/about", get(read_about))
        .route("/api/update", get(update))
        .route("/api/cache/clear", post(cache_clear))
        .route("/api/lossless", get(lossless_status))
        .route("/api/lossless/install", post(lossless_install))
        .route("/api/lossless/key", post(lossless_key))
        .route("/api/lossless/pair", post(lossless_pair))
        .route("/api/lossless/cancel", post(lossless_cancel))
        .route("/api/lossless/remove", post(lossless_remove))
        .route("/api/lossless/qr", get(lossless_qr))
        .route("/ws", get(ws))
        .fallback_service(ServeDir::new(ui_folder()))
        .layer(crate::guard::cors())
        .layer(axum::middleware::from_fn_with_state(
            token,
            crate::guard::guard,
        ))
        .with_state(app)
}

/// The name this TV goes by in Spotify's apps.
pub fn device_name() -> String {
    std::env::var("SONORAD_NAME").unwrap_or_else(|_| DEVICE_NAME.to_owned())
}

/// The folder of the page the TV and a laptop get.
pub fn ui_folder() -> String {
    std::env::var("SONORAD_UI").unwrap_or_else(|_| "ui".to_owned())
}

pub fn bind_address() -> String {
    std::env::var("SONORAD_BIND").unwrap_or_else(|_| "127.0.0.1:8961".to_owned())
}

/// Whether Mareea is what the TV shows, the screen saver over it included.
pub async fn in_front() -> bool {
    front_app()
        .await
        .is_some_and(|front| front == APP || front == SCREEN_SAVER_APP)
}

/// Closes the app, so its next launch starts sonorad again.
pub async fn close_app() {
    let payload = format!(r#"{{"id":"{APP}"}}"#);
    if let Err(error) = crate::luna::call(CLOSE_APP, &payload).await {
        log::debug!("serve: cannot close Mareea: {error:#}");
    }
}

/// Ends sonorad with 1, which `bin/start.sh` starts again a few times while the app is open: going
/// on without the engine or Spotify Connect, it would answer and hear nothing.
fn start_over(why: &str) -> ! {
    log::error!("serve: {why}, starting over");
    std::process::exit(1);
}

// ---------- handlers ----------

struct ApiError(anyhow::Error);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (StatusCode::INTERNAL_SERVER_ERROR, format!("{:#}", self.0)).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;
type AppState = State<Arc<App>>;

async fn me(State(app): AppState) -> ApiResult<MeDto> {
    Ok(Json(MeDto {
        id: app.me.id.clone(),
        name: app.me.name.clone(),
    }))
}

async fn home(State(app): AppState) -> ApiResult<Vec<SectionDto>> {
    Ok(Json((*app.home().await?).clone()))
}

async fn genres(State(app): AppState) -> ApiResult<Arc<Vec<ItemDto>>> {
    Ok(Json(app.genres().await?))
}

async fn genre_page(State(app): AppState, Path(id): Path<String>) -> ApiResult<Arc<GenreDto>> {
    Ok(Json(app.genre(&id).await?))
}

async fn settings(State(app): AppState) -> ApiResult<Settings> {
    Ok(Json(app.settings()))
}

async fn settings_set(
    State(app): AppState,
    Json(change): Json<serde_json::Value>,
) -> ApiResult<Settings> {
    Ok(Json(app.set_settings(&change)?))
}

/// What the Settings page says of the account and of itself.
#[derive(Serialize)]
struct AboutDto {
    account: String,
    device: String,
    #[serde(flatten)]
    about: About,
}

async fn read_about(State(app): AppState) -> ApiResult<AboutDto> {
    Ok(Json(AboutDto {
        account: app.me.name.clone(),
        device: app.device_name.clone(),
        about: about::read(app.soloist, app.born.elapsed(), app.token.clone()).await,
    }))
}

#[derive(Serialize)]
struct UpdateDto {
    /// The release to update to, when this is not the newest.
    newer: Option<Newer>,
}

/// Looks whether there is a newer Mareea.
async fn update() -> ApiResult<UpdateDto> {
    Ok(Json(UpdateDto {
        newer: crate::update::look().await?,
    }))
}

#[derive(Serialize)]
struct ClearedDto {
    freed_mb: u64,
}

/// Clears the songs Soloist keeps on the TV, all but what may be playing.
async fn cache_clear() -> ApiResult<ClearedDto> {
    let freed = tokio::task::spawn_blocking(|| soloist::clear_cache(CACHE_LEFT_MB)).await?;
    Ok(Json(ClearedDto {
        freed_mb: freed >> 20,
    }))
}

/// Where the lossless add-on stands. Asking runs Soloist once for its version, so off the runtime.
async fn lossless_status(State(app): AppState) -> ApiResult<LosslessDto> {
    let (lossless, on) = (app.lossless.clone(), app.soloist);
    Ok(Json(
        tokio::task::spawn_blocking(move || lossless.status(on)).await?,
    ))
}

async fn lossless_install(State(app): AppState) -> ApiResult<LosslessDto> {
    let installed = app.clone();
    app.lossless.install(move |paired| {
        if !paired {
            return;
        }
        if let Err(error) = soloist::enable(true) {
            log::warn!("lossless: cannot switch Soloist on: {error:#}");
        }
        installed.lossless.stand(Stage::Ready);
        tokio::spawn(installed.restart("lossless is set up"));
    })?;
    lossless_status(State(app)).await
}

#[derive(Deserialize)]
struct KeyBody {
    key: String,
}

/// Takes the API key, from the page the TV's QR code opens on a phone, and goes on to the pairing.
async fn lossless_key(State(app): AppState, Json(body): Json<KeyBody>) -> ApiResult<LosslessDto> {
    app.lossless.take_key(&body.key)?;
    app.pair_lossless()?;
    lossless_status(State(app)).await
}

/// Tries the pairing again with the key given before.
async fn lossless_pair(State(app): AppState) -> ApiResult<LosslessDto> {
    app.pair_lossless()?;
    lossless_status(State(app)).await
}

async fn lossless_cancel(State(app): AppState) -> ApiResult<LosslessDto> {
    app.lossless.cancel();
    app.list_in_connect(true);
    lossless_status(State(app)).await
}

/// Removes the add-on, the songs it kept and its pairing. It may be playing, so sonorad starts over
/// and removes it before anything uses it.
async fn lossless_remove(State(app): AppState) -> ApiResult<LosslessDto> {
    app.lossless.cancel();
    crate::lossless::ask_removal()?;
    app.lossless.stand(Stage::Removing);
    tokio::spawn(app.clone().restart("lossless is to be removed"));
    lossless_status(State(app)).await
}

/// The page to paste the API key on, as a QR code for a phone on the same network.
async fn lossless_qr(State(app): AppState) -> Response {
    let token = app
        .token
        .as_ref()
        .map(|token| format!("?token={token}"))
        .unwrap_or_default();
    let code = about::address().and_then(|address| qr_svg(&format!("{address}/key.html{token}")));
    match code {
        Some(code) => ([(header::CONTENT_TYPE, "image/svg+xml")], code).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
pub struct UiQuery {
    pub shown: bool,
}

/// The TV app says it came on screen or left it (see `App::ui_seen`).
async fn ui_seen(State(app): AppState, Query(query): Query<UiQuery>) -> StatusCode {
    app.ui_seen(query.shown);
    StatusCode::NO_CONTENT
}

/// The app in front on the TV, from the application manager.
async fn front_app() -> Option<String> {
    let answer = crate::luna::ask(FOREGROUND, "{}").await.ok()?;
    let value: serde_json::Value = serde_json::from_str(answer.trim()).ok()?;
    value.get("appId")?.as_str().map(str::to_owned)
}

/// How long ago sonorad started, in milliseconds.
fn since_start() -> u128 {
    crate::STARTED
        .get()
        .map_or(0, |started| started.elapsed().as_millis())
}

const FOREGROUND: &str = "luna://com.webos.applicationManager/getForegroundAppInfo";
const POWER_OFF: &str = "luna://com.webos.service.tvpower/power/powerOff";
const CLOSE_APP: &str = "luna://com.webos.applicationManager/closeByAppId";

async fn playlists(State(app): AppState) -> ApiResult<Vec<PlaylistDto>> {
    Ok(Json((*app.library().await?).clone()))
}

async fn liked_tracks(State(app): AppState) -> ApiResult<Vec<TrackDto>> {
    Ok(Json(
        app.page_list("liked", "").await?.iter().map(dto).collect(),
    ))
}

async fn state(State(app): AppState) -> ApiResult<Status> {
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct LyricsParams {
    id: Option<String>,
}

async fn get_lyrics(
    State(app): AppState,
    Query(params): Query<LyricsParams>,
) -> ApiResult<LyricsDto> {
    let track = {
        let inner = app.lock();
        let remote = inner.remote.as_ref().and_then(|r| r.track.as_ref());
        match params.id {
            Some(id) => inner
                .queue
                .iter()
                .chain(remote)
                .find(|t| t.id.as_deref() == Some(id.as_str()))
                .cloned(),
            None => remote.or_else(|| inner.queue.get(inner.index)).cloned(),
        }
    };
    let Some(track) = track else {
        return Err(anyhow!("that track is not in the queue").into());
    };
    let sheet = app.lyrics_for(&track).await;
    Ok(Json((*sheet).clone()))
}

async fn playlist_tracks(State(app): AppState, Path(id): Path<String>) -> ApiResult<Vec<TrackDto>> {
    let list = app.page_list("playlist", &id).await?;
    Ok(Json(list.iter().map(dto).collect()))
}

async fn album_tracks(State(app): AppState, Path(id): Path<String>) -> ApiResult<Vec<TrackDto>> {
    let list = app.page_list("album", &id).await?;
    Ok(Json(list.iter().map(dto).collect()))
}

/// An artist page: the most played songs, then the artist's own albums, the most popular first.
/// The albums rank by the songs `artist_tracks` read, so the catalogue is only asked for the
/// releases: handed as many ranked songs as Spotify ranks itself, it reads no releases for more,
/// and it runs beside the song list instead of after it.
async fn artist_page(State(app): AppState, Path(id): Path<String>) -> ApiResult<ArtistDto> {
    let known = vec![Track::default(); ARTIST_KNOWN];
    let (songs, catalogue, facts) = tokio::join!(
        app.fetch_list("artist", &id),
        app.api.artist_catalogue(&id, &known),
        app.api.artist_facts(&id)
    );
    let songs = songs?;
    let facts = facts.unwrap_or_else(|error| {
        log::warn!("serve: no popular releases or biography of artist {id}: {error:#}");
        ArtistFacts::default()
    });
    let releases = match catalogue {
        Ok(catalogue) => catalogue.albums,
        Err(error) => {
            log::warn!("serve: cannot list the albums of artist {id}: {error:#}");
            Vec::new()
        }
    };
    Ok(Json(ArtistDto {
        top: songs.iter().take(ARTIST_TOP).map(dto).collect(),
        albums: popular_albums(releases, &facts.popular, &songs)
            .iter()
            .map(album_dto)
            .collect(),
        count: songs.len(),
        listeners: facts.monthly_listeners,
        bio: facts.biography,
    }))
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search(State(app): AppState, Query(query): Query<SearchQuery>) -> ApiResult<SearchDto> {
    let q = query.q.as_str();
    let (found, albums, lists, artists) = tokio::join!(
        app.api.search(q),
        app.api.search_albums(q),
        app.api.search_playlists(q),
        app.api.search_artists(q),
    );
    Ok(Json(SearchDto {
        tracks: app
            .keep(list_key("search", q), found?)
            .iter()
            .map(dto)
            .collect(),
        albums: albums.unwrap_or_default(),
        playlists: lists.unwrap_or_default().iter().map(playlist).collect(),
        artists: artists.unwrap_or_default(),
    }))
}

#[derive(Deserialize)]
struct PlayQuery {
    kind: String,
    id: Option<String>,
    q: Option<String>,
    index: Option<usize>,
    /// The song at `index` in the list the UI shows, which may be another one than is kept here.
    track: Option<String>,
    /// Plays with shuffle on or off from here on; left out, shuffle stays as it is.
    shuffle: Option<bool>,
}

async fn play(State(app): AppState, Query(query): Query<PlayQuery>) -> ApiResult<Status> {
    let id = query.id.unwrap_or_default();
    let context = match query.kind.as_str() {
        "playlist" => Some(Collection::Playlist(id.clone())),
        "album" => Some(Collection::Album(id.clone())),
        "liked" => Some(Collection::Saved),
        _ => None,
    };
    let id = match query.kind.as_str() {
        "search" => query.q.unwrap_or_default(),
        _ => id,
    };
    let list = app.list(&query.kind, &id).await?;
    let context = match query.kind.as_str() {
        "radio" => locked(&app.radios)
            .get(&id)
            .cloned()
            .map(Collection::Playlist),
        _ => context,
    };
    let index = query.index.unwrap_or(0);
    let (list, index, context) = match query.track {
        None => (list.to_vec(), index, context),
        Some(track) => match place_of(&list, index, &track) {
            Some(at) => (list.to_vec(), at, context),
            // gone from the list since the UI read it: the song picked still plays, on its own
            None => (vec![app.find_track(&track).await?], 0, None),
        },
    };
    *locked(&app.started_at) = Some(Instant::now());
    app.start(list, index, context, None, query.shuffle)?;
    Ok(Json(app.status()))
}

// The transport endpoints steer the device that plays elsewhere while one is shown (`App::steer`).

async fn pause(State(app): AppState) -> ApiResult<Status> {
    if !app.steer(Command::Pause) {
        app.halt();
    }
    Ok(Json(app.status()))
}

async fn resume(State(app): AppState) -> ApiResult<Status> {
    if !app.steer(Command::Play) {
        app.resume()?;
    }
    Ok(Json(app.status()))
}

async fn toggle(State(app): AppState) -> ApiResult<Status> {
    let playing = matches!(app.status().state, "playing" | "loading");
    let command = match playing {
        true => Command::Pause,
        false => Command::Play,
    };
    if !app.steer(command) {
        match playing {
            true => app.halt(),
            false => app.resume()?,
        }
    }
    Ok(Json(app.status()))
}

async fn next(State(app): AppState) -> ApiResult<Status> {
    if !app.steer(Command::Next) {
        app.step(true)?;
    }
    Ok(Json(app.status()))
}

async fn prev(State(app): AppState) -> ApiResult<Status> {
    if !app.steer(Command::Previous) {
        app.step(false)?;
    }
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct SeekQuery {
    ms: u64,
}

async fn seek(State(app): AppState, Query(query): Query<SeekQuery>) -> ApiResult<Status> {
    let to = Duration::from_millis(query.ms);
    if !app.steer(Command::Seek(to)) {
        app.player.seek(to);
    }
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct VolumeQuery {
    v: f32,
}

async fn volume(State(app): AppState, Query(query): Query<VolumeQuery>) -> ApiResult<Status> {
    let level = match &app.tv_volume {
        Some(_) => {
            let most = app.settings().slider_max as f32 / 100.0;
            slider_volume(app.lock().status.volume, query.v, most)
        }
        None => query.v,
    };
    Ok(Json(app.set_volume(level)))
}

#[derive(Deserialize)]
struct ShuffleQuery {
    on: bool,
}

async fn shuffle(State(app): AppState, Query(query): Query<ShuffleQuery>) -> ApiResult<Status> {
    if !app.steer(Command::Shuffle(query.on)) {
        app.set_shuffle(query.on);
    }
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct RepeatQuery {
    mode: String,
}

async fn repeat(State(app): AppState, Query(query): Query<RepeatQuery>) -> ApiResult<Status> {
    let mode = match query.mode.as_str() {
        "off" => Repeat::Off,
        "all" => Repeat::All,
        "one" => Repeat::One,
        other => return Err(anyhow!("unknown repeat mode `{other}`").into()),
    };
    if !app.steer(Command::Repeat(mode.remote())) {
        app.set_repeat(mode);
    }
    Ok(Json(app.status()))
}

/// Starts a Jam on what plays here, or finds the one that runs; its link comes with the status.
async fn jam_start(State(app): AppState) -> ApiResult<Status> {
    let link = app
        .link
        .as_ref()
        .ok_or_else(|| anyhow!("no Spotify Connect"))?;
    {
        let mut inner = app.lock();
        if inner.remote.is_some() || inner.status.state == "idle" {
            return Err(anyhow!("Play something on this TV first").into());
        }
        inner.jam.started = Some(Instant::now());
        show_jam_link(&mut inner);
        app.publish(&inner);
    }
    link.send(Request::Start);
    Ok(Json(app.status()))
}

/// Has the status carry the link of a session that counts as a Jam (`JamSeen`).
fn show_jam_link(inner: &mut Inner) {
    let others = inner.status.jam.iter().flatten().any(|member| !member.you);
    let counts = others || inner.jam.started.is_some();
    inner.status.jam_link = inner.jam.link.clone().filter(|_| counts);
}

/// Ends the Jam for everyone as its host, or leaves it.
async fn jam_end(State(app): AppState) -> ApiResult<Status> {
    let link = app
        .link
        .as_ref()
        .ok_or_else(|| anyhow!("no Spotify Connect"))?;
    link.send(Request::Leave);
    {
        let mut inner = app.lock();
        inner.jam.started = None;
        inner.status.jam = None;
        show_jam_link(&mut inner);
        app.publish(&inner);
    }
    Ok(Json(app.status()))
}

/// The code a phone's camera reads the Jam's link from.
async fn jam_qr(State(app): AppState) -> Response {
    let Some(code) = app.status().jam_link.and_then(|link| qr_svg(&link)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    ([(header::CONTENT_TYPE, "image/svg+xml")], code).into_response()
}

/// `text` as a QR code in black on white, with the quiet edge readers want around it.
fn qr_svg(text: &str) -> Option<String> {
    const EDGE: i32 = 3;
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let mut dark = String::new();
    for y in 0..code.size() {
        for x in (0..code.size()).filter(|x| code.get_module(*x, y)) {
            dark.push_str(&format!("M{},{}h1v1h-1z", x + EDGE, y + EDGE));
        }
    }
    let size = code.size() + 2 * EDGE;
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" shape-rendering="crispEdges"><path fill="#fff" d="M0,0h{size}v{size}H0z"/><path d="{dark}"/></svg>"##
    ))
}

async fn here(State(app): AppState) -> ApiResult<Status> {
    app.move_here()?;
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct SleepQuery {
    /// In how many minutes; 0 takes the timer back.
    min: Option<u64>,
    /// Once the song that plays ends.
    song: Option<bool>,
}

async fn sleep(State(app): AppState, Query(query): Query<SleepQuery>) -> ApiResult<Status> {
    let sleep = match (query.song == Some(true), query.min.unwrap_or(0)) {
        (true, _) => {
            let inner = app.lock();
            let plays =
                inner.remote.is_none() && matches!(inner.status.state, "playing" | "loading");
            if !plays {
                return Err(anyhow!("Nothing plays on this TV").into());
            }
            Some(Sleep::Song(Duration::from_millis(inner.status.position_ms)))
        }
        (false, 0) => None,
        (false, min) => Some(Sleep::At(
            Instant::now() + Duration::from_secs(min.min(SLEEP_MAX) * 60),
        )),
    };
    app.set_sleep(sleep);
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct LikeQuery {
    saved: bool,
    /// The song, else the one playing.
    id: Option<String>,
}

async fn like(State(app): AppState, Query(query): Query<LikeQuery>) -> ApiResult<Status> {
    let id = match query.id {
        Some(id) => id,
        None => app
            .status()
            .track
            .map(|t| t.id)
            .ok_or_else(|| anyhow!("nothing is playing"))?,
    };
    app.api.set_track_saved(&id, query.saved).await?;
    app.forget_liked();
    {
        let mut saved = locked(&app.saved);
        if query.saved {
            saved.insert(id.clone());
        } else {
            saved.remove(&id);
        }
    }
    let mut inner = app.lock();
    let here = inner.status.track.as_ref().map(|t| t.id.as_str()) == Some(id.as_str());
    if here {
        inner.status.liked = query.saved;
    }
    let remote = inner
        .remote
        .as_mut()
        .filter(|r| r.track_id() == Some(id.as_str()));
    let elsewhere = remote.is_some();
    if let Some(remote) = remote {
        remote.liked = query.saved;
    }
    if here || elsewhere {
        app.publish(&inner);
    }
    Ok(Json(app.stamped(&inner)))
}

#[derive(Deserialize)]
struct QueueAddQuery {
    id: String,
    /// Right after the current track ("Play next") instead of after the songs queued so far.
    next: Option<bool>,
}

/// A song into the queue; with nothing queued at all it simply plays. While another device plays,
/// it goes into that device's queue, where a song queued by hand plays next anyway.
async fn queue_add(State(app): AppState, Query(query): Query<QueueAddQuery>) -> ApiResult<Status> {
    let enqueue = Command::Enqueue {
        id: query.id.clone(),
        added_by: None,
    };
    if app.steer(enqueue) {
        return Ok(Json(app.status()));
    }
    let track = app.find_track(&query.id).await?;
    let empty = app.lock().queue.is_empty();
    match empty {
        true => {
            *locked(&app.started_at) = Some(Instant::now());
            app.start(vec![track], 0, None, None, None)?
        }
        false => app.queue_up(track, query.next.unwrap_or(false)),
    }
    Ok(Json(app.status()))
}

#[derive(Serialize)]
struct ArtistRefDto {
    id: String,
    name: String,
    cover: Option<String>,
}

/// What a song's menu needs beyond its row: whether it is liked, and its artists and album to go to.
#[derive(Serialize)]
struct TrackInfoDto {
    id: String,
    liked: bool,
    artists: Vec<ArtistRefDto>,
    album_id: Option<String>,
    album: String,
    cover: Option<String>,
}

/// A radio as a list to look at first, kept so `play?kind=radio` plays what was shown.
async fn radio_tracks(State(app): AppState, Path(id): Path<String>) -> ApiResult<Vec<TrackDto>> {
    let list = app.list("radio", &id).await?;
    Ok(Json(list.iter().map(dto).collect()))
}

async fn track_info(State(app): AppState, Path(id): Path<String>) -> ApiResult<TrackInfoDto> {
    let track = app.find_track(&id).await?;
    let refs: Vec<(String, String)> = track
        .artist_refs
        .iter()
        .filter_map(|a| Some((a.id.clone()?, a.name.clone())))
        .collect();
    let pictures = match refs.is_empty() {
        true => HashMap::new(),
        false => app
            .api
            .artist_images(refs.iter().map(|(id, _)| id.clone()).collect())
            .await
            .unwrap_or_default(),
    };
    Ok(Json(TrackInfoDto {
        liked: locked(&app.saved).contains(&id),
        artists: refs
            .into_iter()
            .map(|(id, name)| ArtistRefDto {
                cover: pictures.get(&id).cloned(),
                id,
                name,
            })
            .collect(),
        album_id: track.album_id.clone(),
        album: track.album.clone(),
        cover: track.cover.clone(),
        id,
    }))
}

#[derive(Deserialize)]
struct PlaylistSongQuery {
    playlist: String,
    id: String,
}

/// A song into one of the listener's playlists, unless it is there already. The kept list is
/// read again, so a page showing it is drawn again with the song.
async fn playlist_add(
    State(app): AppState,
    Query(query): Query<PlaylistSongQuery>,
) -> ApiResult<Status> {
    let name = app.playlist_name(&query.playlist);
    let shown = app.list("playlist", &query.playlist).await?;
    if shown
        .iter()
        .any(|t| t.id.as_deref() == Some(query.id.as_str()))
    {
        return Err(anyhow!("Already in {name}").into());
    }
    app.api
        .add_track_to_playlist(&query.playlist, &query.id)
        .await?;
    log::info!("serve: added {} to the playlist {name}", query.id);
    app.read_again("playlist", query.playlist, shown);
    app.library_moved(None);
    Ok(Json(app.status()))
}

/// A song out of one of the listener's playlists: the first of it, when it is there more than once.
async fn playlist_remove(
    State(app): AppState,
    Query(query): Query<PlaylistSongQuery>,
) -> ApiResult<Status> {
    let shown = app.list("playlist", &query.playlist).await?;
    app.api
        .remove_track_from_playlist(&query.playlist, &query.id)
        .await?;
    log::info!(
        "serve: removed {} from the playlist {}",
        query.id,
        app.playlist_name(&query.playlist)
    );
    app.read_again("playlist", query.playlist, shown);
    app.library_moved(None);
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct PlaylistNewQuery {
    name: String,
    /// The song it starts with.
    id: String,
}

/// A new playlist of the listener's with one song in it.
async fn playlist_new(
    State(app): AppState,
    Query(query): Query<PlaylistNewQuery>,
) -> ApiResult<Status> {
    let name = query.name.trim();
    if name.is_empty() {
        return Err(anyhow!("The playlist needs a name").into());
    }
    let playlist = app.api.create_playlist(name).await?;
    log::info!("serve: made the playlist {name}");
    // there already even if the song does not go in, so the library is read either way
    let added = app.api.add_track_to_playlist(&playlist, &query.id).await;
    let shown = locked(&app.library).as_ref().map(|(_, list)| list.clone());
    if let Some(shown) = shown {
        let reader = app.clone();
        tokio::spawn(async move { reader.library_again(shown).await });
    }
    if let Err(error) = added {
        return Err(anyhow!("Made {name}, but the song did not go in: {error:#}").into());
    }
    Ok(Json(app.status()))
}

async fn albums(State(app): AppState) -> ApiResult<Arc<Vec<SavedDto>>> {
    Ok(Json(app.saved(Saves::Albums).await?))
}

async fn artists(State(app): AppState) -> ApiResult<Arc<Vec<SavedDto>>> {
    Ok(Json(app.saved(Saves::Artists).await?))
}

#[derive(Deserialize)]
struct SaveQuery {
    id: String,
    saved: bool,
}

/// An album into the Library's saved ones or out of them, which are read again after it.
async fn album_save(State(app): AppState, Query(query): Query<SaveQuery>) -> ApiResult<Status> {
    app.api.set_album_saved(&query.id, query.saved).await?;
    app.saves_moved(Saves::Albums);
    Ok(Json(app.status()))
}

/// Follows an artist, or no longer.
async fn artist_follow(State(app): AppState, Query(query): Query<SaveQuery>) -> ApiResult<Status> {
    app.api.set_artist_saved(&query.id, query.saved).await?;
    app.saves_moved(Saves::Artists);
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct ControlQuery {
    /// `self`, `soloist` or a device id.
    to: String,
    /// start | next | previous | pause | play | shuffle | repeat | queue (never a volume)
    cmd: String,
    /// For start: liked | playlist | album, with `id`, and the song's `index` in that list. For
    /// shuffle: `index` 1 is on. For repeat: off | all | one. For queue: the song's `id`.
    kind: Option<String>,
    id: Option<String>,
    index: Option<usize>,
}

/// Debug: sends a Spotify Connect command from this device to another one (or to itself) the way
/// a phone does, to see what the TV does with a phone's pick, skip or volume without the phone.
async fn debug_control(
    State(app): AppState,
    Query(query): Query<ControlQuery>,
) -> ApiResult<serde_json::Value> {
    let link = app
        .link
        .clone()
        .ok_or_else(|| anyhow!("no Spotify Connect"))?;
    let device = match query.to.as_str() {
        "self" => link.device().to_owned(),
        "soloist" => locked(&app.roster_devices)
            .iter()
            .find(|d| d.name == app.device_name)
            .map(|d| d.id.clone())
            .ok_or_else(|| anyhow!("Soloist is not on the device list"))?,
        other => other.to_owned(),
    };
    let command = match query.cmd.as_str() {
        "start" => {
            let kind = query.kind.as_deref().unwrap_or("liked");
            let id = query.id.clone().unwrap_or_default();
            let list = app.list(kind, &id).await?;
            let index = query.index.unwrap_or(0).min(list.len().saturating_sub(1));
            let track = list
                .get(index)
                .and_then(|t| t.id.clone())
                .ok_or_else(|| anyhow!("no track {index} in {kind}"))?;
            let context = match kind {
                "liked" => Some(Collection::Saved),
                "playlist" => Some(Collection::Playlist(id)),
                "album" => Some(Collection::Album(id)),
                _ => None,
            };
            Command::Start(Start {
                state: Arc::new(Snapshot {
                    track: Some(QueuedTrack::new(track, false)),
                    context,
                    index: Some(index),
                    playing: true,
                    ..Snapshot::default()
                }),
                preserve_queue: false,
                restart: true,
            })
        }
        "next" => Command::Next,
        "previous" => Command::Previous,
        "pause" => Command::Pause,
        "play" => Command::Play,
        "shuffle" => Command::Shuffle(query.index == Some(1)),
        "repeat" => Command::Repeat(match query.kind.as_deref() {
            Some("all") => RemoteRepeat::All,
            Some("one") => RemoteRepeat::One,
            _ => RemoteRepeat::Off,
        }),
        "queue" => Command::Enqueue {
            id: query.id.clone().unwrap_or_default(),
            added_by: None,
        },
        other => return Err(anyhow!("unknown command `{other}`").into()),
    };
    log::info!("debug: sending {} to {device}", query.cmd);
    link.send(Request::Control(device.clone(), command));
    Ok(Json(serde_json::json!({ "to": device })))
}

#[derive(Serialize)]
struct QueueDto {
    /// Queue position of the first track listed, which is the one playing.
    offset: usize,
    total: usize,
    tracks: Vec<TrackDto>,
}

#[derive(Deserialize)]
struct QueueParams {
    limit: Option<usize>,
}

async fn queue(State(app): AppState, Query(params): Query<QueueParams>) -> ApiResult<QueueDto> {
    let limit = params.limit.unwrap_or(100);
    let elsewhere = {
        let inner = app.lock();
        inner
            .remote
            .as_ref()
            .filter(|r| r.track.is_some())
            .map(|r| (r.track.clone(), r.state.upcoming.clone()))
    };
    if let Some((track, upcoming)) = elsewhere {
        // the song that plays there, then what it plays next as far as the songs can be read
        let ids = upcoming
            .iter()
            .take(limit.min(REMOTE_QUEUE).saturating_sub(1))
            .map(|t| t.id.clone())
            .collect();
        let tracks: Vec<TrackDto> = track
            .into_iter()
            .chain(app.resolve(ids).await)
            .map(|t| dto(&t))
            .collect();
        return Ok(Json(QueueDto {
            offset: 0,
            total: upcoming.len() + 1,
            tracks,
        }));
    }
    let inner = app.lock();
    let offset = inner.index.min(inner.queue.len());
    let end = (offset + params.limit.unwrap_or(100)).min(inner.queue.len());
    Ok(Json(QueueDto {
        offset,
        total: inner.queue.len(),
        tracks: inner.queue[offset..end].iter().map(dto).collect(),
    }))
}

#[derive(Deserialize)]
struct JumpQuery {
    index: usize,
    /// The song the UI shows at `index`.
    track: Option<String>,
}

async fn jump(State(app): AppState, Query(query): Query<JumpQuery>) -> ApiResult<Status> {
    if let Some(device) = app.remote_device() {
        return Err(anyhow!("Pick songs from the queue on {}", device.name).into());
    }
    app.jump(query.index, query.track.as_deref())?;
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
struct PerfQuery {
    /// Forces the UI's TV mode on or off for the bench, to compare both on the same screen.
    tv: Option<bool>,
    /// Runs only the page-switch bench: one page opened with each suspect cost turned off in turn.
    pages: Option<bool>,
    /// Runs only the bench of a sheet on the right, on glass and on a plain ground.
    sheets: Option<bool>,
}

/// Asks every open UI to run its bench; the results come back through `perf_report`.
async fn perf_run(State(app): AppState, Query(query): Query<PerfQuery>) -> StatusCode {
    let message = serde_json::json!({ "perf": { "tv": query.tv, "pages": query.pages, "sheets": query.sheets } });
    let _ = app.tx.send(message.to_string());
    StatusCode::NO_CONTENT
}

async fn perf_report(body: String) -> StatusCode {
    let mut line: String = body.chars().take(4000).collect();
    if line.starts_with("bench") {
        line.push_str(&format!(" | WebAppMgr RSS {}", web_app_memory()));
    }
    log::info!("perf: {line}");
    StatusCode::NO_CONTENT
}

/// The resident memory of the TV's web app processes (WebAppMgr hosts every web app and its
/// renderers), largest first, in MB, and their sum.
fn web_app_memory() -> String {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return "unknown".to_owned();
    };
    let mut sizes: Vec<u64> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("status")).ok())
        .filter(|status| {
            status
                .lines()
                .any(|l| l.trim_start_matches("Name:").trim() == "WebAppMgr")
        })
        .filter_map(|status| {
            status
                .lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|kb| kb.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        })
        .collect();
    if sizes.is_empty() {
        return "unknown".to_owned();
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let total: u64 = sizes.iter().sum();
    let each: Vec<String> = sizes.iter().map(|kb| (kb / 1024).to_string()).collect();
    format!("{} = {} MB", each.join("+"), total / 1024)
}

async fn ws(upgrade: WebSocketUpgrade, State(app): AppState) -> Response {
    upgrade.on_upgrade(move |socket| client(socket, app))
}

async fn client(mut socket: WebSocket, app: Arc<App>) {
    let mut updates = app.tx.subscribe();
    let first = serde_json::to_string(&app.status()).unwrap_or_default();
    for news in [settings_json(&app.settings()), first] {
        if socket.send(Message::Text(news.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            update = updates.recv() => match update {
                Ok(json) => {
                    if socket.send(Message::Text(json.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(_)) => {}
                _ => break,
            },
        }
    }
}

#[cfg(test)]
mod tests;
