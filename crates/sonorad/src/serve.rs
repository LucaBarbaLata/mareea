//! `sonorad serve`: HTTP + WebSocket API over Sonora's Spotify backend, for the TV UI.
//!
//! GET  /api/me | /api/home | /api/playlists | /api/liked | /api/state
//! GET  /api/playlist/{id} | /api/album/{id} | /api/search?q=
//! GET  /api/search?q=&kind=tracks|albums|playlists|artists&page=1  more of one kind
//! GET  /api/album/{id}/more  other albums of who made it
//! GET  /api/user/{id}        a profile and its playlists; playlist:<id> is whoever made that one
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
//! POST /api/playlist/save?id=&saved=true|false  someone else's into the library or out of it
//! POST /api/playlist/rename?id=&name=  one of the listener's
//! POST /api/pin?kind=playlist|album|artist&id=&pinned=true|false  to the top of the library, as in Spotify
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

mod api;
mod connect;
mod dto;
mod follow;
mod history;
mod library;
mod life;
mod lists;
mod pages;
mod queue;
mod releases;
mod sleep;
mod system;
mod warm;
mod words;

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use music::connect::{
    Collection, Connect, Device, Naming, Repeat as RemoteRepeat, Request, Snapshot,
};
use music::equalizer::{Curve, EqualizerWriter};
use music::{
    Analyzer, LyricsProvider, Meter, MusicApi, PlaybackConfig, Player, ProviderSession, Quality,
    Track, Transcode,
};
use serde::Serialize;
use tokio::sync::{Notify, broadcast};

use crate::lossless::Lossless;
use crate::settings::Settings;
use crate::tv_volume::TvVolume;
use api::routes;
use connect::{JamMemberDto, Remote, RemoteDto, snapshot};
use dto::{
    GenreDto, ItemDto, Mark, MeDto, PlaylistDto, SavedDto, SectionDto, TrackDto, dto, shelf_json,
};
use follow::Listed;
use library::Saves;
use lists::{list_key, newest_first, same_tracks};
use queue::upcoming;
use sleep::{Sleep, SleepDto};
use warm::Stash;
use words::LyricsDto;

pub use dto::popular_albums;
pub use life::{close_app, in_front};
pub use system::UiQuery;
pub use warm::read_stash;
pub use words::{LYRICS_PRIORITY, lyric_sources};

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
/// The name on the account's Spotify Connect device list, unless SONORAD_NAME says otherwise.
/// Soloist goes by it too (`soloist/run.sh` renames it), as the device that plays.
const DEVICE_NAME: &str = "LG webOS TV (Mareea)";
/// How many track lists are kept at most.
const LISTS: usize = 16;
/// A kept list read or checked this recently is answered without reading it again.
const LIST_FRESH: Duration = Duration::from_secs(30);
/// How many of the library's playlists are read at start, so the first look at them is instant.
const WARM_PLAYLISTS: usize = 6;
/// How many lyrics sheets are kept; the oldest goes first.
const LYRICS_KEPT: usize = 50;
/// Mareea, the TV app, which carries sonorad and starts it (`bin/start.sh`).
const APP: &str = "com.lucariki.mareea";
/// What is in front instead of Mareea without the app having been left.
const SCREEN_SAVER_APP: &str = "com.webos.app.screensaver";
/// How long the read-ahead waits once Home is read, and between one list and the next, when the last run
/// stashed what it reads: all of it can be shown already, and reading it takes the TV's processor from
/// the first look at Home.
const READ_AHEAD_AFTER: Duration = Duration::from_secs(8);
const READ_AHEAD_PAUSE: Duration = Duration::from_millis(500);
/// How many songs of the queue the UI lists.
const QUEUE_SHOWN: usize = 60;

fn ms(duration: Duration) -> u64 {
    duration.as_millis() as u64
}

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
    /// How much of the current song was heard, for Recently played.
    listened: history::Listened,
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
/// Where everything of the library stands in Spotify's own list of it, by uri, and when that was read
/// and at which `library_turn`; without those it is read again.
type Marks = (Option<(Instant, u64)>, Arc<HashMap<String, Mark>>);

/// The home feed and when it was last read, or a read of it started.
type Feed = (Instant, Arc<Vec<SectionDto>>);

/// The genre list and when it was last read, or a read of it started.
type Genres = (Instant, Arc<Vec<ItemDto>>);

/// A genre's page and when it was read.
type GenrePage = (Instant, Arc<GenreDto>);

/// A lyrics sheet and when it was found.
type Sheet = (Instant, Arc<LyricsDto>);

/// What was taken out last of Liked Songs and of a playlist, for Undo to put back where it was.
#[derive(Default)]
struct Taken {
    /// The song, and when it had been liked.
    liked: Option<(String, i64)>,
    /// The playlist, the song and its row there.
    listed: Option<(String, String, usize)>,
}

struct App {
    me: MeDto,
    api: Arc<dyn MusicApi>,
    player: Box<dyn Player>,
    inner: Mutex<Inner>,
    saved: Mutex<HashSet<String>>,
    taken: Mutex<Taken>,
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
    /// The songs that played here, the last one first (`history`).
    recent: Mutex<Arc<Vec<Track>>>,
    /// What the followed artists put out lately, as last looked for (`releases`).
    releases: Mutex<Arc<releases::Releases>>,
    /// Held while a stash is written, so two writes never meet (`stash_now`).
    stashing: Mutex<()>,
    /// The library's playlists, answered at once and read again in the background.
    library: Mutex<Option<Shelf>>,
    /// The library's saved albums and followed artists, kept like the playlists.
    albums: Mutex<Option<Saved>>,
    /// Counts the changes made to the library here. A read of it that began before the last one
    /// has the library from before that, and is dropped: the read after the change is on its way.
    library_turn: AtomicU64,
    /// Held while they are read, so the shelves that ask together share one read.
    marks: tokio::sync::Mutex<Marks>,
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
    /// What Soloist last listed next, for a pick that is followed after it (`follow_pick`).
    listed: Mutex<Option<Listed>>,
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
                theirs: HashSet::new(),
                shuffle: false,
                repeat: Repeat::Off,
                context: None,
                foreign: None,
                loaded: Instant::now(),
                claimed: false,
                listed_volume: tv_volume.is_some().then_some(LISTED_VOLUME),
                sleep: None,
                listened: history::Listened::default(),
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
            taken: Mutex::default(),
            lyric_sources: lyric_sources(),
            lyrics_cache: Mutex::new(HashMap::new()),
            lists: Mutex::new(HashMap::new()),
            stashed_lists: Mutex::new(HashMap::new()),
            stashed_home: Mutex::new(None),
            recent: Mutex::default(),
            releases: Mutex::default(),
            stashing: Mutex::new(()),
            library: Mutex::new(None),
            albums: Mutex::new(None),
            library_turn: AtomicU64::new(0),
            marks: tokio::sync::Mutex::default(),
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

    /// The TV's volume moved (the remote, another app): show it here.
    fn on_tv_volume(&self, level: f32) {
        let mut inner = self.lock();
        if (inner.status.volume - level).abs() < 0.005 {
            return;
        }
        inner.status.volume = level;
        self.publish(&inner);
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

/// Where the UI's slider takes the TV's volume from `now`: down as far as asked, up by `SLIDER_LEAP`
/// at most, and never up past `most`.
fn slider_volume(now: f32, asked: f32, most: f32) -> f32 {
    asked.min((now + SLIDER_LEAP).min(most).max(now))
}

/// The settings as a UI hears of them on its socket.
fn settings_json(settings: &Settings) -> String {
    serde_json::json!({ "settings": settings }).to_string()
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
    tokio::spawn(
        app.clone()
            .watch_releases(releases::FIRST_LOOK, releases::BETWEEN),
    );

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
        let pause = match locked(&liked.library).is_some() {
            true => READ_AHEAD_PAUSE,
            false => Duration::ZERO,
        };
        if !pause.is_zero() {
            tokio::time::sleep(READ_AHEAD_AFTER).await;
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
        tokio::time::sleep(pause).await;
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
            tokio::time::sleep(pause).await;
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
            tokio::time::sleep(pause).await;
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

/// Ends sonorad with 1, which `bin/start.sh` starts again a few times while the app is open: going
/// on without the engine or Spotify Connect, it would answer and hear nothing.
fn start_over(why: &str) -> ! {
    log::error!("serve: {why}, starting over");
    std::process::exit(1);
}

/// How long ago sonorad started, in milliseconds.
fn since_start() -> u128 {
    crate::STARTED
        .get()
        .map_or(0, |started| started.elapsed().as_millis())
}

#[cfg(test)]
mod shop;
#[cfg(test)]
mod tests;
