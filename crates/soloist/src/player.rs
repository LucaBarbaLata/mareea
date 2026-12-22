//! The Soloist engine: the program run as a daemon and steered over its WebSocket.
//!
//! The daemon is a whole Spotify player with a queue, autoplay and a volume of its own, and
//! Sonora wants none of that. It is handed one track at a time and everything it does beyond
//! that track is undone: shuffle and repeat are switched off, its volume is held where Sonora's
//! is, and a track it moves on to by itself is stopped and reported as the end of the one that
//! was asked for. Sonora's queue then says what plays next.
//!
//! The daemon's queue is all the account's other devices see of it. So while Sonora plays an
//! album or playlist in its own order, the track is started inside that collection, and the
//! other devices list what follows. The daemon takes no starting track with a collection, so
//! it starts the first one muted and is skipped forward to the wanted one. Tracks the account
//! queued by hand are skipped through on the way and dropped, since Sonora's queue is the one
//! that says what plays. When the daemon then goes on to the collection's next track by
//! itself, and that is the track Sonora names next, the join is kept as with a queued track.
//!
//! The one thing borrowed from the daemon's queue is the join between two tracks. With gapless
//! playback on, the track Sonora says comes next is put on the daemon's queue in the last
//! seconds of the current one, so the daemon goes from one to the other by itself. When it does,
//! the current track is reported as ended and the load that follows finds the next one already
//! playing. Queued any earlier, the daemon would crossfade into it whenever the account's own
//! Spotify settings ask for a crossfade.
//!
//! Five things in here are learned from the daemon rather than its documentation. A bare `play`
//! starts sound without making the daemon the account's active device, so `activate` goes first.
//! Becoming active, the daemon takes over whatever the account played last and reports that
//! before the command that follows lands, so nothing it says counts for a track until it has
//! acknowledged the command that starts it.
//! While another device has playback, the daemon goes on reporting that playback as if it were
//! its own: a song picked on a phone, its progress, its end. None of it is followed, ended,
//! paused or queued onto until the daemon is the active device again, since the commands that
//! would answer it reach the phone or take its playback away. A volume reaches it too, so the daemon
//! is given none until it has playback, and what it reports of its own until then is old.
//! A seek sent while a track is still loading is dropped, so every seek is sent again until a
//! position report lands near it. And the end of a track arrives as whichever of three things
//! the daemon feels like: another track, `idle`, or a pause nobody asked for.

use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use async_trait::async_trait;
use futures::{SinkExt as _, StreamExt as _};
use music::{
    Encoding, Normalisation, PlaybackConfig, PlaybackEvent, PlaybackEvents, Quality, TrackSignal,
};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use super::audio::CACHE_MB;
use super::daemon::{RUNNING, follow, launch, stop};
use super::wire::{self, Event, Playback, Status};
use super::{QUALITIES, binary, data, key, paired_account, prefs, recheck};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

const TRACK_PREFIX: &str = "spotify:track:";
/// The files the daemon writes its WebSocket address into once it listens.
const WS_ADDR: &str = "ws.addr";
const WS_PORT: &str = "ws.port";
/// What the daemon decodes every track to.
const RATE: u32 = 44_100;
const CHANNELS: u16 = 2;

/// How long the daemon gets to open its WebSocket.
const STARTUP: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);
/// How often seeks are looked at again.
const TICK: Duration = Duration::from_millis(250);
const SEEK_RETRY: Duration = Duration::from_millis(500);
/// How long a seek is waited on before the track is let through wherever it stands.
const SEEK_PATIENCE: Duration = Duration::from_secs(15);
/// How close to a seek's target a position report has to be for the seek to have landed.
const SEEK_NEAR: Duration = Duration::from_secs(3);
/// A start this close to the beginning needs no seek.
const OPENING: Duration = Duration::from_secs(1);
/// The stretch at the end of a track in which a pause nobody asked for means it is over.
const TAIL: Duration = Duration::from_secs(10);
/// The entry that ends a list of tracks. What the daemon lists after it is its collection over again.
const DELIMITER: &str = "spotify:delimiter";
/// How close to its end a track that stopped has ended. Further from it, it was paused.
const END_NEAR: Duration = Duration::from_millis(1500);
/// How long a track that stopped at its end waits to be ended. Another device that takes playback
/// stops the daemon too, and the daemon says it stopped before it says why.
const STOP_PATIENCE: Duration = Duration::from_secs(2);
/// How far past its length a track's clock may run before it is taken to have ended unsaid.
const OVERRUN: Duration = Duration::from_secs(3);
/// How long the daemon gets to say where such a track is before it is ended: one that stopped to
/// load is behind the clock, and has its last seconds still to play.
const CHECK_PATIENCE: Duration = Duration::from_secs(1);
/// How long before the end of a track the next one goes on the daemon's queue.
const FEED_LEAD: Duration = Duration::from_secs(8);
/// How long before the end it goes there even when the daemon has not listed what it plays next.
const FEED_LAST: Duration = Duration::from_secs(5);
/// How long a track the daemon went on to by itself may play before Sonora has to have asked
/// for it. Past that it is stopped, as at the end of Sonora's queue.
const ADOPT_PATIENCE: Duration = Duration::from_secs(2);
/// How long the daemon gets to say what a track one of Spotify's apps started plays in, before it
/// is offered with what was heard last.
const PICK_PATIENCE: Duration = Duration::from_secs(1);
/// How long a track one of Spotify's apps started plays before the host (`follow_picks`) has to
/// have asked for it: the host reads the album or playlist it plays in first.
const FOLLOW_PATIENCE: Duration = Duration::from_secs(8);
/// How long the daemon gets to acknowledge the command that starts a track before its reports
/// are trusted without one.
const ACK_PATIENCE: Duration = Duration::from_secs(3);
/// The furthest into an album or playlist the daemon is skipped to reach a track. A track
/// further in is played on its own.
const MAX_SKIPS: usize = 50;
/// How many upcoming tracks are asked for once the daemon starts a collection.
const QUEUE_LIMIT: usize = 100;
/// How many it lists when it is not asked for a number, as whenever it lists them by itself. With as
/// many tracks queued by hand, nothing is left in that of what comes after them.
const QUEUE_SHORT: usize = 10;
/// How long the daemon gets to reach a track started inside its collection before the track is
/// played on its own, as when the collection never lists it or the skips went past it.
const ENTER_PATIENCE: Duration = Duration::from_secs(3);
/// How long the daemon gets to say it plays the wanted track before it is asked. It says nothing
/// when that track was playing already and starts over.
const START_PROBE: Duration = Duration::from_millis(700);
/// How many sign-ins in a row Spotify may turn down before the setup is taken to be broken. One
/// refusal can be a passing fault the next start does not repeat.
const REFUSALS: u8 = 2;
/// How long after the daemon is handed a volume (as it takes playback, or after a mute) another one
/// it reports is from before, and not one of Spotify's apps moving it.
const HANDED: Duration = Duration::from_secs(2);

/// What the daemon prints when Spotify turns its sign-in down.
const REFUSED: &str = "login failed";
/// What it prints while it has no sign-in to restore, and also while it is still restoring one.
const UNPAIRED: &str = "waiting for login";
/// What it prints when it takes playback and when another device takes it away. Its
/// `device_changed` message says the same, and whichever comes first counts.
const BECAME_ACTIVE: &str = "became active device";
const LEFT_ACTIVE: &str = "no longer active device";

/// Transport control of a Soloist daemon. Dropping it stops the daemon.
pub struct Engine {
    commands: UnboundedSender<Command>,
}

impl Engine {
    /// Plays a track from `at`, or with `play` off keeps it ready there for `play`.
    pub fn load(&self, track_id: &str, at: Duration, play: bool) {
        self.ask(Command::Load {
            id: track_id.to_owned(),
            at,
            play,
        });
    }

    pub fn play(&self) {
        self.ask(Command::Play);
    }

    pub fn pause(&self) {
        self.ask(Command::Pause);
    }

    pub fn seek(&self, position: Duration) {
        self.ask(Command::Seek(position));
    }

    /// Names the track that follows the current one, which a gapless engine joins to it.
    pub fn line_up(&self, track_id: &str) {
        self.ask(Command::Next(track_id.to_owned()));
    }

    /// Takes back the track `line_up` named, as when what comes next changed.
    pub fn line_down(&self) {
        self.ask(Command::Unline);
    }

    /// Names the album or playlist URI the next `load` starts its track inside.
    pub fn within(&self, context: Option<String>) {
        self.ask(Command::Within(context));
    }

    pub fn set_gain(&self, gain: f32) {
        self.ask(Command::Volume(percent(gain)));
    }

    /// Starts the daemon without playing, so it is on the account's device list before anything
    /// plays here (see [`crate::signed_in`]).
    pub fn warm(&self) {
        self.ask(Command::Warm);
    }

    fn ask(&self, command: Command) {
        self.commands.send(command).ok();
    }
}

/// The engine's events, in the order the daemon's reports led to them.
pub struct Events(UnboundedReceiver<PlaybackEvent>);

#[async_trait]
impl PlaybackEvents for Events {
    async fn next(&mut self) -> Option<PlaybackEvent> {
        self.0.recv().await
    }
}

/// Starts a daemon and the thread that steers it. The daemon comes up at once, so the first
/// track does not wait for it to sign in.
pub fn start(config: &PlaybackConfig) -> (Engine, Events) {
    let setup = Setup {
        normalise: config.normalisation,
        gapless: config.gapless,
        quality: config.quality,
        interval: config.position_interval,
    };
    begin(setup, percent(config.gain))
}

fn begin(setup: Setup, volume: u8) -> (Engine, Events) {
    let (commands, asked) = unbounded_channel();
    let (events, reported) = unbounded_channel();
    let brain = Brain::new(setup, volume, events);
    let spawned = std::thread::Builder::new()
        .name("soloist".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            match runtime {
                Ok(runtime) => runtime.block_on(brain.run(asked)),
                Err(error) => log::error!("playback: cannot build the soloist runtime: {error}"),
            }
        });
    if let Err(error) = spawned {
        log::error!("playback: cannot spawn the soloist thread: {error}");
    }
    (Engine { commands }, Events(reported))
}

enum Command {
    Load {
        id: String,
        at: Duration,
        play: bool,
    },
    Play,
    Pause,
    Seek(Duration),
    Volume(u8),
    Next(String),
    Unline,
    Within(Option<String>),
    Warm,
}

/// What a daemon is started with, beyond the key.
#[derive(Clone, Copy)]
struct Setup {
    normalise: bool,
    gapless: bool,
    quality: Quality,
    /// How often progress is reported while a track plays.
    interval: Duration,
}

/// The track Sonora asked for and how far the daemon has got with it.
struct Track {
    id: String,
    uri: String,
    /// Where it starts.
    start: Duration,
    /// Whether it waits for `play` before the daemon hears of it.
    parked: bool,
    /// Whether the daemon has been told to play it.
    sent: bool,
    /// The command that starts it: `play`, or a skip onto the daemon's queue.
    starter: &'static str,
    /// When that command went out.
    asked: Instant,
    /// When the daemon was last asked whether it plays it (`START_PROBE`).
    probed: Instant,
    /// Whether the daemon took that command. What it reports before then is the account's last
    /// playback, which can be this very track at the very place it is to start from.
    accepted: bool,
    /// Whether the daemon has said it plays it.
    started: bool,
    /// Whether the listener wants it paused.
    held: bool,
    /// Whether `Playing` was the last state reported, so each change is reported once.
    playing: bool,
    seek: Option<Seek>,
    /// Where it stood at `stamp`.
    position: Duration,
    stamp: Instant,
    duration: Option<Duration>,
    /// The album or playlist it is started inside, when Sonora's queue follows one.
    context: Option<String>,
    /// Whether the daemon was told to start that collection and waits for its listing to be
    /// skipped forward to this track.
    entering: bool,
    /// When the daemon was asked where it is, its clock having run past the end (`OVERRUN`).
    checked: Option<Instant>,
    /// What it answered the last time. The same again is a daemon that stands still.
    answer: Option<Duration>,
    /// Whether the daemon was asked what it plays after this track (`feed`).
    listing: bool,
    /// When it stopped within `TAIL` of its end, until that is known to be its end or a pause.
    stopped: Option<Instant>,
}

impl Track {
    /// Where the track is now: the last report, run on by the clock while it plays.
    fn live(&self) -> Duration {
        match self.playing {
            true => self.position + self.stamp.elapsed(),
            false => self.position,
        }
    }

    fn place(&mut self, at: Duration) {
        self.position = at;
        self.stamp = Instant::now();
    }

    /// Whether the track is within `TAIL` of its end, or far enough in when its length is not
    /// known.
    fn in_tail(&self) -> bool {
        match self.duration {
            Some(duration) => self.live() + TAIL >= duration,
            None => self.live() >= TAIL,
        }
    }

    /// Puts the track back to before the daemon heard of it, to start again from where it is.
    fn rewind(&mut self) {
        self.start = self.live();
        self.place(self.start);
        self.sent = false;
        self.accepted = false;
        self.started = false;
        self.playing = false;
        self.seek = None;
        self.entering = false;
        self.checked = None;
        self.answer = None;
        self.listing = false;
        self.stopped = None;
    }
}

/// A seek the daemon has not confirmed yet.
struct Seek {
    to: Duration,
    /// When it was first and last sent.
    since: Instant,
    asked: Instant,
    /// Whether the daemon took it. It turns a seek down while the track is still loading, and
    /// a position reported before it took one says nothing of where the seek went.
    taken: bool,
    /// Whether it is the seek that starts a track somewhere other than its beginning, which
    /// ends in `Playing` rather than `Seeked`.
    opening: bool,
}

/// What the daemon last said it is doing.
#[derive(Default)]
struct Heard {
    uri: String,
    /// What it plays from: an album or playlist, or the track itself when it was given one.
    context: String,
    status: Status,
    position: Duration,
    /// The last track it gave a length for, and that length.
    length: Option<(String, Duration)>,
}

impl Heard {
    /// Takes in the track the daemon names. The position heard before was the last track's: kept,
    /// it put a track just begun near its end, and the next one on the daemon's queue at once.
    fn move_to(&mut self, uri: String) {
        if self.uri != uri {
            self.position = Duration::ZERO;
            self.uri = uri;
        }
    }
}

/// What a list of upcoming tracks from the daemon is.
#[derive(Debug, PartialEq)]
enum Seen {
    Whole,
    /// Only its first tracks, as it lists them unasked: the whole one has to be asked for.
    Cut,
    /// Such a one again, for which the whole one was asked already.
    Again,
}

/// Tells the lists the daemon cut at `QUEUE_SHORT` from whole ones.
#[derive(Default)]
struct Window {
    /// The last cut one, after the track it was listed for.
    cut: Vec<String>,
    asked: bool,
}

impl Window {
    fn see(&mut self, track: &str, upcoming: &[String]) -> Seen {
        // the next one to come is taken for the answer: were it not, the answer still follows
        let answer = std::mem::take(&mut self.asked);
        if answer || upcoming.len() != QUEUE_SHORT {
            return Seen::Whole;
        }
        let same = self
            .cut
            .split_first()
            .is_some_and(|(at, rest)| at == track && rest == upcoming);
        if same {
            return Seen::Again;
        }
        self.cut = std::iter::once(track.to_owned())
            .chain(upcoming.iter().cloned())
            .collect();
        self.asked = true;
        Seen::Cut
    }
}

/// The engine's own loop: commands in, the daemon's reports in, events out.
struct Brain {
    setup: Setup,
    events: UnboundedSender<PlaybackEvent>,
    link: Option<Link>,
    /// Whether the daemon is signed in, before which it takes no command.
    signed_in: bool,
    /// Whether the daemon is the account's active device. Until it is, what it reports is
    /// another device's playback.
    active: bool,
    /// Whether the daemon said so itself. Its answer to `activate`, which `active` goes by too, can
    /// come over a second before it has playback, and a volume sent in between sets the device
    /// that still has it.
    confirmed: bool,
    /// Sonora's volume, from 0 to 100.
    volume: u8,
    /// When the daemon was last handed a volume its reports may be behind (`HANDED`).
    handed: Option<Instant>,
    /// Whether the daemon's volume is held at zero while an opening seek lands, so the start of
    /// the track is not heard before the place it was asked to start from.
    muted: bool,
    track: Option<Track>,
    heard: Heard,
    /// The track Sonora says comes next, held until the current one is near its end.
    next: Option<String>,
    /// The track Sonora says comes next, kept with gapless playback off too, for when the
    /// daemon goes on to it inside an album or playlist.
    after: Option<String>,
    /// The album or playlist the next load starts its track inside.
    within: Option<String>,
    /// Everything the daemon plays after the current track, as it last listed it: the account's
    /// queued tracks first, then the rest of the collection.
    upcoming: Vec<String>,
    /// Whether what it listed is all of it.
    window: Window,
    /// The track the daemon was on when it sent `upcoming`. A track change it reports before
    /// the next listing leaves `upcoming` describing the track before.
    listed: String,
    /// The track the daemon played before the one it was on when it sent `upcoming`, which
    /// comes first in its list of previous tracks.
    behind: Option<String>,
    /// Skips sent that the daemon has not taken yet.
    skipping: usize,
    /// The track put on the daemon's queue to follow the current one.
    fed: Option<String>,
    /// Whether Sonora took back the track on the daemon's queue. It cannot be taken off, so it is
    /// stopped when the daemon goes on to it.
    recalled: bool,
    /// The tracks on the daemon's queue as it last listed them. The account's own queued
    /// tracks are among them, and those are not Sonora's to move or skip.
    queue: Vec<String>,
    /// The queued track the daemon went on to, and when, until Sonora asks for it.
    adopted: Option<(String, Instant)>,
    /// When a track one of Spotify's apps started was noticed, until it is offered (`offer_pick`).
    picked: Option<Instant>,
    /// The options the daemon last reported, and the ones the host that follows its order was told.
    options: wire::Options,
    told: Option<wire::Options>,
    /// When progress was last reported.
    reported: Instant,
    /// Sign-ins Spotify turned down since the last one it took.
    refusals: u8,
    /// Whether a too-old build was already replaced once, so it is not fetched in a loop.
    refreshed: bool,
    /// Whether the setup proved broken. Nothing is started again until a new engine.
    dead: bool,
}

impl Brain {
    fn new(setup: Setup, volume: u8, events: UnboundedSender<PlaybackEvent>) -> Self {
        Self {
            setup,
            events,
            link: None,
            signed_in: false,
            active: false,
            confirmed: false,
            volume,
            handed: None,
            muted: false,
            track: None,
            heard: Heard::default(),
            next: None,
            after: None,
            within: None,
            upcoming: Vec::new(),
            window: Window::default(),
            listed: String::new(),
            behind: None,
            skipping: 0,
            fed: None,
            recalled: false,
            queue: Vec::new(),
            adopted: None,
            picked: None,
            options: wire::Options::default(),
            told: None,
            reported: Instant::now(),
            refusals: 0,
            refreshed: false,
            dead: false,
        }
    }

    async fn run(mut self, mut commands: UnboundedReceiver<Command>) {
        self.wake();
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => self.command(command),
                    None => break,
                },
                incoming = next(&mut self.link) => self.incoming(incoming),
                _ = ticker.tick() => self.tick(),
            }
        }
        if let Some(link) = self.link.take() {
            link.close().await;
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Load { id, at, play } => self.load(id, at, play),
            Command::Play => self.play(),
            Command::Pause => self.pause(),
            Command::Seek(to) => self.seek(to),
            Command::Volume(volume) => {
                self.volume = volume;
                if !self.muted {
                    self.send_volume();
                }
            }
            Command::Next(id) => {
                let uri = format!("{TRACK_PREFIX}{id}");
                self.after = Some(uri.clone());
                if self.setup.gapless {
                    // the track already on the daemon's queue is the one wanted after all
                    if self.fed.as_ref() == Some(&uri) {
                        self.recalled = false;
                    }
                    self.next = Some(uri);
                    self.feed();
                }
            }
            Command::Unline => {
                self.next = None;
                self.after = None;
                self.recalled = self.fed.is_some();
            }
            Command::Within(context) => self.within = context,
            Command::Warm => self.wake(),
        }
    }

    fn load(&mut self, id: String, at: Duration, play: bool) {
        if self.dead {
            return self.report(PlaybackEvent::Refused);
        }
        let uri = format!("{TRACK_PREFIX}{id}");
        let adopted = self.adopted.take().map(|(adopted, _)| adopted);
        self.picked = None;
        // One of Spotify's apps went on to another track before this one, offered or gone on to,
        // was asked for. Playing this one would undo that and leave the app's collection.
        let passed = play
            && self.active
            && adopted.as_ref() == Some(&uri)
            && self.heard.uri != uri
            && self.heard.status == Status::Playing;
        if passed && self.offer_pick() {
            log::debug!("soloist: {uri} was passed by meanwhile");
            self.track = None;
            self.next = None;
            self.after = None;
            return;
        }
        // Another device took playback between the daemon going on to this track (or one of
        // Spotify's apps picking it) and the load that asks for it. Playing it here would take
        // that playback back, so it waits paused for the listener's own `play`.
        let left = !self.active && adopted.as_ref() == Some(&uri);
        let play = play && !left;
        // the daemon went on to this very track from its queue and is playing it already
        let joined =
            play && at <= OPENING && adopted.as_ref() == Some(&uri) && self.heard.uri == uri;
        let sounding =
            !left && (adopted.is_some() || self.track.as_ref().is_some_and(|track| track.started));
        let duration = self
            .heard
            .length
            .as_ref()
            .filter(|(known, _)| *known == uri)
            .map(|(_, duration)| *duration);
        let context = self.within.take();
        self.next = None;
        self.after = None;
        self.recalled = false;
        self.unmute();
        self.report(PlaybackEvent::Loading {
            id: Some(id.clone()),
            at,
        });
        self.report(PlaybackEvent::Signal {
            id: id.clone(),
            track: self.signal(),
        });
        let position = match joined {
            true => self.heard.position,
            false => at,
        };
        self.track = Some(Track {
            uri,
            id: id.clone(),
            start: at,
            parked: !play,
            sent: joined,
            starter: "play",
            asked: Instant::now(),
            probed: Instant::now(),
            accepted: joined,
            started: joined,
            held: !play,
            playing: joined,
            seek: None,
            position,
            stamp: Instant::now(),
            duration,
            context,
            entering: false,
            checked: None,
            answer: None,
            listing: false,
            stopped: None,
        });
        if joined {
            // where it is and how long, as a transfer joins it halfway through
            self.send("get_state", json!({}));
            self.ask_listing();
            return self.report(PlaybackEvent::Playing {
                id: Some(id),
                at: position,
            });
        }
        match play {
            true => self.advance(),
            false => {
                if sounding {
                    self.send("pause", json!({}));
                }
                self.report(PlaybackEvent::Paused { id: Some(id), at });
            }
        }
    }

    /// Hands the wanted track to the daemon once both are ready for it.
    fn advance(&mut self) {
        self.wake();
        if !self.signed_in {
            return;
        }
        let Some(track) = self.track.as_mut() else {
            return;
        };
        if track.parked || track.sent {
            return;
        }
        track.sent = true;
        let uri = track.uri.clone();
        let opening = track.start > OPENING;
        // what the daemon said of the track before this one says nothing of the new one
        self.heard.status = Status::Unknown;
        self.heard.position = Duration::ZERO;
        // A track Sonora queued and no longer wants next is still on the daemon's queue, where
        // it would play after this one. Moving on to it is the only way to take it off.
        let stale = self.fed.take().filter(|fed| self.queue.contains(fed));
        if crate::follows_order()
            && let Some(at) = self.on_the_way(&uri)
        {
            return self.skip_onto(at, opening);
        }
        if let Some(context) = self.track.as_ref().and_then(|track| track.context.clone()) {
            match self.enter_through_host(&context, opening, stale.is_some()) {
                Some(true) => return,
                // the host cannot reach the daemon: the track is played on its own
                Some(false) => {
                    if let Some(track) = self.track.as_mut() {
                        track.context = None;
                    }
                }
                None => return self.enter(context, opening),
            }
        }
        let wanted = stale.as_ref() == Some(&uri);
        if let Some(track) = self.track.as_mut() {
            track.asked = Instant::now();
            track.starter = match wanted {
                true => "skip_next",
                false => "play",
            };
        }
        if opening || (stale.is_some() && !wanted) {
            self.mute();
        }
        self.claim();
        if stale.is_some() {
            self.skip(1);
        }
        if !wanted {
            self.send("play", json!({ "uri": uri }));
        }
    }

    /// How many tracks the daemon has ahead of `uri`, when it has it next or on its queue. Such a
    /// track is skipped to: started another way, it would stay there and play again.
    fn on_the_way(&self, uri: &str) -> Option<usize> {
        let current = self.active && self.skipping == 0 && self.listed == self.heard.uri;
        self.upcoming
            .iter()
            .take(self.queue.len().max(1))
            .position(|next| next == uri)
            .filter(|_| current)
    }

    /// Skips to the wanted track, past `at` others.
    fn skip_onto(&mut self, at: usize, opening: bool) {
        if let Some(track) = self.track.as_mut() {
            track.asked = Instant::now();
            track.entering = false;
            track.starter = "skip_next";
        }
        if opening || at > 0 {
            self.mute();
        }
        self.skip(at + 1);
    }

    /// Has the host start the wanted track inside its collection (`crate::start_inside`). Says
    /// whether it is on its way, or `None` without such a host. No command of ours starts it, so
    /// there is none to wait for: the daemon's reports of the track count at once.
    fn enter_through_host(&mut self, context: &str, opening: bool, stale: bool) -> Option<bool> {
        let track = self.track.as_mut()?;
        track.asked = Instant::now();
        track.entering = false;
        if !crate::ask_start(&track.uri, context)? {
            return Some(false);
        }
        log::debug!("soloist: the host starts {} inside {context}", track.uri);
        track.starter = "play";
        track.accepted = true;
        if opening || stale {
            self.mute();
        }
        // a track Sonora queued and no longer wants would play after this one
        if stale {
            self.skip(1);
        }
        Some(true)
    }

    /// Starts the wanted track inside its album or playlist. Inside that collection already,
    /// the daemon is skipped straight to it. Otherwise the collection is started and `arrive`
    /// skips forward once the daemon lists it. Tracks the account queued by hand come first in
    /// the daemon's list, so the skips play through them and they are gone afterwards.
    fn enter(&mut self, context: String, opening: bool) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        // the listing only counts for the track the daemon was on when it was taken
        let current =
            self.heard.context == context && self.skipping == 0 && self.listed == self.heard.uri;
        let skips = match current {
            true => self.upcoming.iter().position(|uri| *uri == track.uri),
            false => None,
        }
        .filter(|at| *at < MAX_SKIPS);
        track.asked = Instant::now();
        track.starter = match skips {
            Some(_) => "skip_next",
            None => "play",
        };
        track.entering = skips.is_none();
        if opening || skips != Some(0) {
            self.mute();
        }
        self.claim();
        match skips {
            Some(at) => {
                log::debug!("soloist: skipping {} ahead in the collection", at + 1);
                self.skip(at + 1);
            }
            None => {
                log::debug!("soloist: starting the track's collection");
                self.send("play", json!({ "uri": context }));
            }
        }
    }

    /// Skips a collection the daemon just started forward to the wanted track, once it lists
    /// it among what follows. A listing without it is waited past, since the first track of
    /// the collection is the one playing and can be named after the listing. `tick` plays the
    /// track on its own when no listing holds it in time.
    fn arrive(&mut self) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        let listed = track.entering
            && track.accepted
            && track.context.as_deref() == Some(self.heard.context.as_str());
        if !listed {
            return;
        }
        if track.started || self.heard.uri == track.uri {
            track.entering = false;
            return;
        }
        let Some(at) = self
            .upcoming
            .iter()
            .position(|listed| *listed == track.uri)
            .filter(|at| *at < MAX_SKIPS)
        else {
            return;
        };
        track.entering = false;
        log::debug!("soloist: skipping {} ahead in the collection", at + 1);
        self.skip(at + 1);
    }

    /// Sends `times` skips, counted until the daemon takes each, since its listing of what
    /// follows is only current once none is left.
    fn skip(&mut self, times: usize) {
        for _ in 0..times {
            self.send("skip_next", json!({}));
        }
        self.skipping += times;
    }

    /// Puts the track that comes next on the daemon's queue once the current one is in its
    /// last seconds. It waits while the account has queued tracks of its own, which would play
    /// first, and while the current track's length is not known. Never while another device
    /// plays, whose queue it would land on.
    ///
    /// A track the daemon goes on to by itself is not queued as well, or the account's apps would
    /// show it twice and it would play twice. So what the daemon lists after this very track is
    /// asked for first, whatever it plays from: an app's pick plays in a collection Sonora did
    /// not start.
    fn feed(&mut self) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        let due = self.active
            && track.started
            && track.seek.is_none()
            && track
                .duration
                .is_some_and(|duration| track.live() + FEED_LEAD >= duration);
        // what an app queued comes first, unless the host that follows the daemon's order has it next
        let theirs = !self.queue.is_empty() && self.queue.first() != self.next.as_ref();
        if !due || self.fed.is_some() || theirs {
            return;
        }
        if self.next.is_none() {
            return;
        }
        let listed = self.listed == track.uri;
        let last = track
            .duration
            .is_some_and(|duration| track.live() + FEED_LAST >= duration);
        if !listed && !last {
            if !std::mem::replace(&mut track.listing, true) {
                self.send("get_queue", json!({ "limit": QUEUE_LIMIT }));
            }
            return;
        }
        let Some(next) = self.next.take() else {
            return;
        };
        if listed && self.upcoming.first() == Some(&next) {
            log::debug!("soloist: the daemon goes on to the next track by itself");
            self.fed = Some(next);
            return;
        }
        log::debug!("soloist: queueing the next track on the daemon");
        self.send("add_to_queue", json!({ "uri": next }));
        self.send("get_queue", json!({ "limit": QUEUE_LIMIT }));
        self.fed = Some(next);
    }

    fn play(&mut self) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        track.held = false;
        track.parked = false;
        match track.started {
            true => self.send("play", json!({})),
            false => self.advance(),
        }
    }

    fn pause(&mut self) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        track.held = true;
        if track.started {
            return self.send("pause", json!({}));
        }
        if !track.sent {
            track.parked = true;
            let (id, at) = (Some(track.id.clone()), track.start);
            self.report(PlaybackEvent::Paused { id, at });
        }
    }

    fn seek(&mut self, to: Duration) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        if !track.started {
            track.start = to;
            track.place(to);
            let (id, sent) = (Some(track.id.clone()), track.sent);
            return match sent {
                // the daemon is loading it, and the opening seek takes it there once it plays
                true if to > OPENING => self.mute(),
                true => {}
                false => self.report(PlaybackEvent::Seeked { id, at: to }),
            };
        }
        let now = Instant::now();
        track.seek = Some(Seek {
            to,
            since: now,
            asked: now,
            taken: false,
            opening: false,
        });
        self.send("seek", json!({ "position_ms": millis(to) }));
    }

    /// Sends an unconfirmed seek again, gives up on one that never lands, ends a track whose
    /// clock ran past its length with no word from the daemon, and reports progress.
    fn tick(&mut self) {
        let now = Instant::now();
        if self
            .picked
            .is_some_and(|since| now.duration_since(since) > PICK_PATIENCE)
        {
            self.hand_pick();
        }
        let patience = match crate::follows_picks() {
            true => FOLLOW_PATIENCE,
            false => ADOPT_PATIENCE,
        };
        if let Some((_, since)) = &self.adopted
            && now.duration_since(*since) > patience
        {
            // Sonora had nothing to play after the track before it. Once another device has
            // playback, what plays is not the daemon's to stop.
            log::debug!("soloist: nothing asked for the queued track, stopping it");
            self.adopted = None;
            if self.active {
                self.send("pause", json!({}));
            }
        }
        let Some(track) = self.track.as_mut() else {
            return;
        };
        if track.sent && !track.accepted && now.duration_since(track.asked) > ACK_PATIENCE {
            log::debug!("soloist: the daemon acknowledged no start, going by its reports");
            track.accepted = true;
            let entering = track.entering;
            self.send("get_state", json!({}));
            if entering {
                self.send("get_queue", json!({ "limit": QUEUE_LIMIT }));
            }
            return;
        }
        // a collection that never lists the track, or skips that went past it, leave it unstarted
        // and muted, so it is played on its own. Not one that waits parked: on 2026-12-02 that sent the
        // laptop that had taken playback back to the song it had left.
        let lost = track.context.is_some()
            && track.sent
            && track.accepted
            && !track.started
            && self.heard.uri != track.uri
            && now.duration_since(track.asked) > ENTER_PATIENCE;
        if lost {
            log::debug!("soloist: the collection did not reach the track, playing it alone");
            track.entering = false;
            track.context = None;
            let uri = track.uri.clone();
            self.send("play", json!({ "uri": uri }));
            return;
        }
        let silent = track.sent && track.accepted && !track.started && self.heard.uri == track.uri;
        if silent && now.duration_since(track.asked.max(track.probed)) > START_PROBE {
            track.probed = now;
            return self.send("get_state", json!({}));
        }
        if let Some(seek) = track.seek.as_mut() {
            if now.duration_since(seek.since) > SEEK_PATIENCE {
                log::warn!("soloist: the daemon never confirmed a seek");
                return self.landed();
            }
            // a seek names no track, so once the daemon moved on it would land on the next one
            if now.duration_since(seek.asked) >= SEEK_RETRY && self.heard.uri == track.uri {
                seek.asked = now;
                let to = seek.to;
                self.send("seek", json!({ "position_ms": millis(to) }));
            }
            return;
        }
        if let Some(since) = track.stopped {
            if now.duration_since(since) > STOP_PATIENCE {
                self.judge_stop(true);
            }
            return;
        }
        // The clock says nothing once another device has playback: on 2026-12-01 a phone's song
        // ran 3 s behind it, and the end this inferred made the daemon take playback.
        let overran = self.active
            && track.playing
            && track
                .duration
                .is_some_and(|duration| track.live() > duration + OVERRUN);
        if overran {
            return match track.checked {
                None => {
                    log::debug!("soloist: the clock ran past the track's end, asking where it is");
                    track.checked = Some(now);
                    self.send("get_state", json!({}));
                }
                Some(asked) if now.duration_since(asked) < CHECK_PATIENCE => {}
                Some(_) => {
                    log::debug!("soloist: the track ran past its end unsaid");
                    self.finish();
                }
            };
        }
        if track.playing && now.duration_since(self.reported) >= self.setup.interval {
            let (id, at) = (Some(track.id.clone()), track.live());
            self.reported = now;
            self.report(PlaybackEvent::Position { id, at });
        }
        self.feed();
    }

    fn incoming(&mut self, incoming: Incoming) {
        match incoming {
            Incoming::Event(event) => self.event(event),
            Incoming::Line(line) => self.line(&line),
            Incoming::Gone(end) => self.gone(end),
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::AuthState { logged_in } => {
                crate::set_signed_in(logged_in);
                let was = std::mem::replace(&mut self.signed_in, logged_in);
                if logged_in && !was {
                    self.refusals = 0;
                    self.settle();
                    self.advance();
                }
            }
            Event::PlaybackState(playback) => {
                self.hear(playback);
                self.judge_stop(false);
                if self.picked.is_some() {
                    self.hand_pick();
                }
            }
            Event::PlaybackChanged(playback) => self.hear(playback),
            Event::TrackChanged { item } => {
                if let Some(item) = item.filter(|item| !item.uri.is_empty()) {
                    self.learn_length(&item);
                    self.heard.move_to(item.uri);
                    self.observe(true);
                }
            }
            Event::PositionSync { position } => {
                self.heard.position = position.at();
                self.follow_position();
            }
            Event::ContextChanged { context } => {
                if let Some(context) = context.filter(|context| !context.uri.is_empty()) {
                    self.heard.context = context.uri;
                }
            }
            Event::QueueChanged { previous, upcoming } => {
                let mut sources: Vec<(&str, usize)> = Vec::new();
                for entry in &upcoming {
                    let ends = entry.item.as_ref().is_some_and(|i| i.uri == DELIMITER);
                    let from = if ends { "delimiter" } else { entry.source() };
                    match sources.last_mut() {
                        Some((source, count)) if *source == from => *count += 1,
                        _ => sources.push((from, 1)),
                    }
                }
                log::debug!("soloist: the daemon lists {sources:?} next");
                let uris = |keep: fn(&wire::Queued) -> bool| {
                    upcoming
                        .iter()
                        .filter(|entry| keep(entry))
                        .filter_map(|entry| entry.item.as_ref())
                        .map(|item| item.uri.clone())
                        .collect()
                };
                self.queue = uris(wire::Queued::queued);
                self.upcoming = uris(|_| true);
                self.listed = self.heard.uri.clone();
                self.behind = previous
                    .iter()
                    .find_map(|entry| entry.item.as_ref())
                    .map(|item| item.uri.clone());
                self.arrive();
                match self.window.see(&self.listed, &self.upcoming) {
                    Seen::Whole => self.tell_listing(),
                    Seen::Cut => self.ask_listing(),
                    Seen::Again => {}
                }
            }
            Event::VolumeChanged { volume } => self.hold_volume(volume),
            Event::OptionsChanged { options } => {
                self.hear_options(options);
            }
            Event::DeviceChanged { is_active } => self.confirm(is_active),
            Event::CommandResult { command } => {
                match command.as_str() {
                    "skip_next" => self.skipping = self.skipping.saturating_sub(1),
                    "activate" => self.set_active(true),
                    _ => {}
                }
                self.acknowledged(&command);
            }
            Event::Error { message } => {
                // a seek is turned down while the track loads, and is simply sent again
                let seeking = self
                    .track
                    .as_ref()
                    .is_some_and(|track| track.seek.is_some());
                match seeking && message.starts_with("seek failed") {
                    true => log::debug!("soloist: the daemon is not ready to seek: {message}"),
                    false => log::warn!("soloist: the daemon turned a command down: {message}"),
                }
            }
            Event::Other => {}
        }
    }

    /// Notes that the daemon took a command: the one that starts the wanted track, after which
    /// its reports are about that track, or a seek.
    fn acknowledged(&mut self, command: &str) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        if command == "seek" {
            if let Some(seek) = track.seek.as_mut() {
                seek.taken = true;
            }
            return;
        }
        if !track.sent || track.accepted || command != track.starter {
            return;
        }
        track.accepted = true;
        let entering = track.entering;
        // the report that named the track may have come ahead of the acknowledgement
        self.heard.status = Status::Unknown;
        self.heard.position = Duration::ZERO;
        self.send("get_state", json!({}));
        if entering {
            self.send("get_queue", json!({ "limit": QUEUE_LIMIT }));
        }
    }

    /// Takes in a playback report and acts on what changed.
    fn hear(&mut self, playback: Playback) {
        if let Some(item) = playback.item.filter(|item| !item.uri.is_empty()) {
            self.learn_length(&item);
            self.heard.move_to(item.uri);
        }
        if let Some(context) = playback.context.filter(|context| !context.uri.is_empty()) {
            self.heard.context = context.uri;
        }
        if let Some(status) = playback.status {
            self.heard.status = status;
        }
        if let Some(volume) = playback.volume {
            self.hold_volume(volume);
        }
        if let Some(options) = playback.options {
            self.hear_options(options);
        }
        let placed = playback.position.is_some();
        match (playback.position, &self.track) {
            (Some(position), _) => self.heard.position = position.at(),
            // a pause can come without a position, and the last one heard is seconds old by then
            (None, Some(track))
                if track.playing && track.seek.is_none() && track.uri == self.heard.uri =>
            {
                self.heard.position = track.live();
            }
            (None, _) => {}
        }
        self.observe(false);
        if placed {
            self.follow_position();
        }
    }

    /// Keeps the length the daemon gives for a track, and reports it the first time it is the
    /// wanted track's.
    fn learn_length(&mut self, item: &wire::Entity) {
        let Some(duration) = item.duration() else {
            return;
        };
        self.heard.length = Some((item.uri.clone(), duration));
        let Some(track) = self.track.as_mut().filter(|track| track.uri == item.uri) else {
            return;
        };
        if track.duration.replace(duration) != Some(duration) {
            let id = Some(track.id.clone());
            self.report(PlaybackEvent::Length { id, duration });
        }
    }

    /// Compares what the daemon does with what was asked of it. `announced` says the daemon
    /// just named the track it moved to, which counts as playing it even before a status says so.
    fn observe(&mut self, announced: bool) {
        let Some(track) = self.track.as_mut() else {
            // Something was started on the daemon from one of Spotify's apps. Sonora shows
            // none of it, so it does not get to play, unless the host follows picks. A track
            // the daemon went on to from its queue is Sonora's own, and waits for the load that
            // asks for it. While another device has playback, what plays is that device's:
            // neither followed nor stopped. A pick reported before the daemon says it took
            // playback is looked at again once it does (`set_active`).
            if !self.active {
                return;
            }
            if self.adopted.is_none() && self.heard.status == Status::Playing && !self.offer_pick()
            {
                self.send("pause", json!({}));
            }
            return;
        };
        if !track.sent {
            // Parked here (loaded paused, or kept when another device took playback), and the
            // daemon, the active device, plays anyway: one of Spotify's apps resumed it or played
            // on it. Nothing was reported of it, and the host showed paused while it played
            // (sonorad's dock after a Play from the phone, 2026-11-27).
            if self.active && self.heard.status == Status::Playing {
                self.resumed();
            }
            return;
        }
        if !track.accepted {
            return;
        }
        let same = self.heard.uri == track.uri;
        let id = Some(track.id.clone());
        if !track.started {
            // between taking the command and acting on it the daemon can still name another track
            if !same || !(announced || self.heard.status == Status::Playing) {
                return;
            }
            track.started = true;
            self.ask_listing();
            let Some(track) = self.track.as_mut() else {
                return;
            };
            let (start, held) = (track.start, track.held);
            if track.duration.is_none() {
                // only the whole picture is sure to carry the track's length
                self.send("get_state", json!({}));
            }
            if held {
                self.send("pause", json!({}));
                self.report(PlaybackEvent::Paused {
                    id: id.clone(),
                    at: start,
                });
            }
            if start > OPENING {
                let now = Instant::now();
                if let Some(track) = self.track.as_mut() {
                    track.seek = Some(Seek {
                        to: start,
                        since: now,
                        asked: now,
                        taken: false,
                        opening: true,
                    });
                }
                return self.send("seek", json!({ "position_ms": millis(start) }));
            }
            self.unmute();
            if !held {
                // A position report names no track, and the daemon sends one for the track it
                // leaves after taking the command. A track started from its beginning is not
                // that far in yet.
                let at = match self.heard.position > SEEK_NEAR {
                    true => start,
                    false => self.heard.position,
                };
                if let Some(track) = self.track.as_mut() {
                    track.playing = true;
                    track.place(at);
                }
                self.report(PlaybackEvent::Playing { id, at });
            }
            return;
        }
        if !same {
            let queued = self.fed.as_ref() == Some(&self.heard.uri) && !self.recalled;
            // Inside the collection the daemon went on to its next track, by itself or because
            // one of Spotify's apps skipped there. Sonora names its next track only near the end,
            // so the listing taken for the wanted track says it too. The load that answers the
            // end joins the track when it is Sonora's next as well.
            let inside = track
                .context
                .as_deref()
                .is_some_and(|context| same_context(context, &self.heard.context));
            let listed = self.listed == track.uri;
            let natural = listed && self.upcoming.first() == Some(&self.heard.uri);
            let after = self.after.as_ref() == Some(&self.heard.uri);
            // a song an app queued plays outside the collection, and so is what follows it
            let followed = (inside && (after || natural)) || (after && crate::follows_order());
            // one of Spotify's apps went back a track inside the collection
            let back = inside && listed && self.behind.as_ref() == Some(&self.heard.uri);
            // a change at the end of the track is the daemon going on by itself, not a pick
            let tail = track.in_tail();
            return match (queued || followed, back) {
                (true, _) => self.hand_over(),
                (false, true) => self.step_back(),
                (false, false) if crate::follows_picks() && !tail => {
                    // one of Spotify's apps picked another track: the host follows it
                    self.track = None;
                    self.next = None;
                    self.after = None;
                    self.unmute();
                    self.offer_pick();
                }
                (false, false) => {
                    // past the one track it was given the daemon went on by itself
                    log::debug!("soloist: the daemon moved on to another track");
                    self.finish()
                }
            };
        }
        match self.heard.status {
            Status::Idle => self.finish(),
            Status::Paused if !track.held && track.in_tail() => {
                // its end, a pause or another device: the whole picture says where it stopped
                if track.stopped.is_none() {
                    track.stopped = Some(Instant::now());
                    self.send("get_state", json!({}));
                }
            }
            Status::Paused => self.paused(),
            Status::Playing if track.playing => track.stopped = None,
            Status::Playing if !track.playing && track.seek.is_none() => {
                let at = self.heard.position;
                track.held = false;
                track.playing = true;
                track.place(at);
                self.report(PlaybackEvent::Playing { id, at });
            }
            Status::Playing | Status::Buffering | Status::Unknown => {}
        }
    }

    /// Follows a pause made in one of Spotify's apps.
    fn paused(&mut self) {
        let at = self.heard.position;
        let Some(track) = self.track.as_mut() else {
            return;
        };
        track.held = true;
        track.stopped = None;
        if std::mem::replace(&mut track.playing, false) {
            track.place(at);
            let id = Some(track.id.clone());
            self.report(PlaybackEvent::Paused { id, at });
        }
    }

    /// Settles what a track that stopped near its end did, now that the daemon said where it is, or
    /// once it is `late` and no other device is known to have taken playback.
    fn judge_stop(&mut self, late: bool) {
        let at = self.heard.position;
        let Some(track) = self.track.as_ref().filter(|track| track.stopped.is_some()) else {
            return;
        };
        let ended = at.is_zero()
            || track
                .duration
                .is_none_or(|duration| at + END_NEAR >= duration);
        match (ended, late) {
            (false, _) => {
                log::debug!("soloist: stopped at {at:?}, short of the end: a pause");
                self.paused();
            }
            (true, true) => self.finish(),
            (true, false) => {}
        }
    }

    /// Acts on a position report: a seek that landed, or progress.
    fn follow_position(&mut self) {
        let at = self.heard.position;
        let Some(track) = self.track.as_mut() else {
            return;
        };
        if !track.started || self.heard.uri != track.uri {
            return;
        }
        let landed = track
            .seek
            .as_ref()
            .map(|seek| seek.taken && at.abs_diff(seek.to) <= SEEK_NEAR);
        match landed {
            Some(true) => self.landed(),
            Some(false) => {}
            None => {
                if track.checked.is_some() {
                    let ended = track.duration.is_some_and(|duration| at >= duration);
                    if ended || track.answer == Some(at) {
                        return; // `tick` ends it
                    }
                    log::debug!("soloist: the daemon is only at {at:?}, the track goes on");
                    track.checked = None;
                    track.answer = Some(at);
                }
                track.place(at);
                if track.playing {
                    let id = Some(track.id.clone());
                    self.reported = Instant::now();
                    self.report(PlaybackEvent::Position { id, at });
                }
                self.feed();
            }
        }
    }

    /// Closes the seek under way and reports where the track now is.
    fn landed(&mut self) {
        let at = self.heard.position;
        let Some(track) = self.track.as_mut() else {
            return;
        };
        let Some(seek) = track.seek.take() else {
            return;
        };
        track.place(at);
        let id = Some(track.id.clone());
        let starts = seek.opening && !track.held;
        if starts {
            track.playing = true;
        }
        self.unmute();
        match starts {
            true => self.report(PlaybackEvent::Playing { id, at }),
            false => self.report(PlaybackEvent::Seeked { id, at }),
        }
    }

    /// Ends the wanted track as the daemon goes on to the one Sonora plays next. That one keeps
    /// playing, since the load Sonora answers the end with is for it.
    fn hand_over(&mut self) {
        let Some(track) = self.track.take() else {
            return;
        };
        log::debug!("soloist: the daemon went on to the next track");
        self.fed = None;
        self.after = None;
        self.adopted = Some((self.heard.uri.clone(), Instant::now()));
        self.report(PlaybackEvent::Ended { id: Some(track.id) });
    }

    /// Leaves the wanted track for the one before it, which the daemon went back to and keeps
    /// playing, since the queue steps back and asks for that track.
    fn step_back(&mut self) {
        let Some(track) = self.track.take() else {
            return;
        };
        log::debug!("soloist: the daemon went back to the track before");
        self.next = None;
        self.after = None;
        self.adopted = Some((self.heard.uri.clone(), Instant::now()));
        self.report(PlaybackEvent::SteppedBack { id: Some(track.id) });
    }

    /// Takes up what the daemon plays while the wanted track waits parked: the very track is
    /// reported playing from where the daemon is, another one is a pick, followed or stopped as
    /// any pick from idle.
    fn resumed(&mut self) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        if self.heard.uri != track.uri {
            log::debug!("soloist: one of Spotify's apps played another track on the parked one");
            self.track = None;
            self.next = None;
            self.after = None;
            self.unmute();
            if !self.offer_pick() {
                self.send("pause", json!({}));
            }
            return;
        }
        log::debug!("soloist: one of Spotify's apps resumed the parked track");
        track.parked = false;
        track.held = false;
        track.sent = true;
        track.accepted = true;
        track.started = true;
        track.playing = true;
        track.entering = false;
        track.seek = None;
        track.place(self.heard.position);
        let (id, at) = (Some(track.id.clone()), self.heard.position);
        let unknown = track.duration.is_none();
        self.report(PlaybackEvent::Playing { id, at });
        if unknown {
            // only the whole picture is sure to carry the track's length
            self.send("get_state", json!({}));
        }
    }

    /// Offers the track the daemon plays to the host that follows picks, and keeps it playing
    /// for the load that asks for it. Says whether there is a host to take it. The daemon names the
    /// track before the album or playlist it was started in, so it is asked for the whole picture
    /// first, and the offer goes out with the answer (`hand_pick`).
    fn offer_pick(&mut self) -> bool {
        if !crate::follows_picks() || !self.heard.uri.starts_with(TRACK_PREFIX) {
            return false;
        }
        if self.picked.is_none() {
            self.picked = Some(Instant::now());
            self.send("get_state", json!({}));
        }
        true
    }

    /// Hands the host the track that waited for what it plays in.
    fn hand_pick(&mut self) {
        self.picked = None;
        // another device took playback meanwhile, or a load came for another track
        if !self.active || self.track.is_some() {
            return;
        }
        let Some(id) = self.heard.uri.strip_prefix(TRACK_PREFIX) else {
            return;
        };
        let pick = crate::Pick {
            track: id.to_owned(),
            context: Some(self.heard.context.clone()).filter(|context| !context.is_empty()),
        };
        log::debug!(
            "soloist: one of Spotify's apps started {} in {:?}, offered to the host",
            self.heard.uri,
            self.heard.context
        );
        if crate::tell_pick(pick) {
            self.adopted = Some((self.heard.uri.clone(), Instant::now()));
        }
    }

    /// Ends the wanted track and stops whatever the daemon went on to.
    fn finish(&mut self) {
        let Some(track) = self.track.take() else {
            return;
        };
        self.next = None;
        self.unmute();
        // not only while `Playing`: a track it went on to is often still `Buffering`
        if self.heard.status != Status::Idle {
            self.send("pause", json!({}));
        }
        self.report(PlaybackEvent::Ended { id: Some(track.id) });
    }

    /// Another device took playback, which stops the daemon. The track is kept where it was,
    /// paused, so `play` takes playback back and goes on from there.
    fn taken(&mut self) {
        let Some(track) = self.track.as_mut() else {
            return;
        };
        if !track.started {
            return;
        }
        log::info!("soloist: another device took playback");
        let was_playing = track.playing;
        track.rewind();
        track.parked = true;
        track.held = true;
        self.next = None;
        let (id, at) = (Some(track.id.clone()), track.start);
        self.unmute();
        if was_playing {
            self.report(PlaybackEvent::Paused { id, at });
        }
    }

    fn line(&mut self, line: &str) {
        if line.contains(REFUSED) {
            self.refusals += 1;
            log::warn!("soloist: spotify turned the sign-in down");
            match self.refusals >= REFUSALS {
                true => self.refuse(),
                false => {
                    self.hang_up();
                    self.fail();
                }
            }
        } else if line.contains(UNPAIRED) && paired_account().is_none() {
            log::warn!("soloist: the daemon has no sign-in left and has to be paired again");
            self.refuse();
        } else if line.contains(BECAME_ACTIVE) {
            self.confirm(true);
        } else if line.contains(LEFT_ACTIVE) {
            self.confirm(false);
        }
    }

    /// Takes the daemon's own word on whether it has playback. As it takes it, it is handed the
    /// volume, which may have moved while another device played.
    fn confirm(&mut self, on: bool) {
        if std::mem::replace(&mut self.confirmed, on) != on && on {
            self.hand_volume();
        }
        self.set_active(on);
    }

    /// Notes whether the daemon is the account's active device, from its message, its printed
    /// line or its answer to `activate`, whichever comes first. Taking playback, it gets its
    /// options put right and what it already reports is looked at again, as a pick from one of
    /// Spotify's apps can come in before it says it took playback. Losing it, the wanted track
    /// is parked (`taken`).
    fn set_active(&mut self, on: bool) {
        if std::mem::replace(&mut self.active, on) == on {
            return;
        }
        log::debug!(
            "soloist: the daemon {} the active device",
            match on {
                true => "is now",
                false => "is no longer",
            }
        );
        match on {
            true => {
                self.settle_options();
                self.observe(false);
            }
            false => {
                // what the daemon plays from next is whatever the other device leaves
                self.heard.context.clear();
                self.upcoming.clear();
                self.picked = None;
                self.told = None;
                self.taken();
            }
        }
    }

    fn gone(&mut self, end: End) {
        self.link = None;
        self.signed_in = false;
        self.active = false;
        self.confirmed = false;
        self.picked = None;
        crate::set_signed_in(false);
        self.muted = false;
        self.next = None;
        self.after = None;
        self.fed = None;
        self.recalled = false;
        self.adopted = None;
        self.queue.clear();
        self.upcoming.clear();
        self.skipping = 0;
        self.listed.clear();
        self.behind = None;
        self.heard.context.clear();
        match end {
            End::Closed => {}
            End::Expired if !self.refreshed => {
                log::info!("soloist: the build is too old, fetching the current one");
                self.refreshed = true;
                if let Some(track) = self.track.as_mut() {
                    track.rewind();
                }
                self.link = Some(Link::open(self.setup, self.volume, true));
            }
            End::Unready => {
                recheck();
                self.refuse();
            }
            End::Expired | End::Failed => self.fail(),
        }
    }

    /// Gives up on the wanted track. The next load starts a new daemon.
    fn fail(&mut self) {
        if let Some(track) = self.track.take() {
            self.report(PlaybackEvent::Unavailable {
                id: Some(track.id),
                timed_out: false,
            });
        }
    }

    /// Reports that the setup no longer works and stops for good.
    fn refuse(&mut self) {
        self.dead = true;
        self.track = None;
        self.hang_up();
        self.report(PlaybackEvent::Refused);
    }

    /// Starts a daemon when none runs.
    fn wake(&mut self) {
        if self.link.is_none() && !self.dead {
            self.link = Some(Link::open(self.setup, self.volume, false));
        }
    }

    /// Stops the daemon without waiting for it.
    fn hang_up(&mut self) {
        self.signed_in = false;
        self.confirmed = false;
        crate::set_signed_in(false);
        self.muted = false;
        if let Some(link) = self.link.take() {
            tokio::spawn(link.close());
        }
    }

    /// Puts a daemon that just signed in the way Sonora needs it.
    fn settle(&mut self) {
        self.settle_options();
        self.send_volume();
        self.send("get_queue", json!({ "limit": QUEUE_LIMIT }));
    }

    /// The daemon restores the account's shuffle and repeat, either of which would have it play
    /// something other than the one track it is given. While another device plays, the options
    /// it reports are that device's, so they are left alone until the daemon takes playback.
    ///
    /// A host that follows the daemon's order is told them instead (`crate::follow_order`).
    fn settle_options(&mut self) {
        if !self.active {
            return;
        }
        if !crate::follows_order() {
            return self.send_options();
        }
        if self.told.as_ref() == Some(&self.options) {
            return;
        }
        self.told = Some(self.options.clone());
        log::debug!("soloist: the daemon is on {:?}", self.options);
        crate::tell_order(crate::Order::Options {
            shuffle: self.options.shuffle,
            repeat: self.options.repeat(),
        });
        self.ask_listing();
    }

    fn hear_options(&mut self, options: wire::Options) {
        let meddles = options.meddles();
        self.options = options;
        if meddles || crate::follows_order() {
            self.settle_options();
        }
    }

    /// Asks the daemon what it plays next, for a host that follows its order.
    fn ask_listing(&self) {
        if crate::follows_order() {
            self.send("get_queue", json!({ "limit": QUEUE_LIMIT }));
        }
    }

    /// Tells the host that follows the daemon's order what comes next. Not between skips, when
    /// the listing is behind.
    fn tell_listing(&self) {
        if !self.active || self.skipping > 0 || !crate::follows_order() {
            return;
        }
        let id = |uri: &String| uri.strip_prefix(TRACK_PREFIX).map(str::to_owned);
        let Some(track) = id(&self.heard.uri) else {
            return;
        };
        crate::tell_order(crate::Order::Listing {
            track,
            queued: self.queue.iter().filter_map(id).collect(),
            // the queued ones come first in the whole listing
            upcoming: self
                .upcoming
                .iter()
                .skip(self.queue.len())
                .take_while(|uri| *uri != DELIMITER)
                .filter_map(id)
                .collect(),
        });
    }

    fn send_options(&self) {
        if crate::follows_order() {
            return;
        }
        self.send("set_shuffle", json!({ "enabled": false }));
        self.send("set_repeat_track", json!({ "enabled": false }));
        self.send("set_repeat_context", json!({ "enabled": false }));
    }

    /// Makes the daemon the account's active device, with its options put right ahead of the
    /// command that starts a track. A bare `play` starts sound without making it active.
    fn claim(&mut self) {
        self.send("activate", json!({}));
        self.send_options();
    }

    /// Puts the daemon's volume back when one of Spotify's apps moved it. Sonora's own volume
    /// is the one the listener sees, unless the host follows the daemon's (`follow_volume`). Without
    /// playback the daemon is where it was left, which says nothing: on 2026-12-02 the TV went to
    /// that as a phone gave playback back.
    fn hold_volume(&mut self, volume: u8) {
        log::debug!(
            "soloist: the daemon is at volume {volume} (ours {}, muted {})",
            self.volume,
            self.muted
        );
        if !self.confirmed {
            return;
        }
        let behind = self.handed.is_some_and(|at| at.elapsed() < HANDED);
        if !self.muted && !behind && volume != self.volume && crate::tell_volume(volume) {
            // the host does not play at the daemon's volume (sonorad: the TV's own); the daemon's 0
            // is the skip mute, so it keeps the least it has and its stream goes on
            self.volume = volume.max(1);
            if volume == 0 {
                self.send_volume();
            }
            return;
        }
        if volume.abs_diff(self.wanted_volume()) > 1 {
            self.send_volume();
        }
    }

    /// Where the daemon's volume belongs: where Sonora's is, or at zero while it is muted.
    fn wanted_volume(&self) -> u8 {
        match self.muted {
            true => 0,
            false => self.volume,
        }
    }

    /// Sets the daemon's volume, once it has playback. Before, the command would set the volume of
    /// the device that has it, and the daemon gets its volume as it takes playback (`confirm`).
    fn send_volume(&self) {
        if self.confirmed {
            self.send("set_volume", json!({ "volume": self.wanted_volume() }));
        }
    }

    /// Sets the daemon's volume where it may still report another one for a while (`HANDED`).
    fn hand_volume(&mut self) {
        self.handed = Some(Instant::now());
        self.send_volume();
    }

    fn mute(&mut self) {
        if !std::mem::replace(&mut self.muted, true) {
            self.send_volume();
        }
    }

    fn unmute(&mut self) {
        if std::mem::replace(&mut self.muted, false) {
            self.hand_volume();
        }
    }

    /// What every track played here is: the level asked for, decoded by the daemon to 44.1 kHz
    /// stereo and normalised there. The daemon never says what it fetched, so the level is the
    /// ceiling Spotify's own apps show too.
    fn signal(&self) -> TrackSignal {
        TrackSignal {
            encoding: offered(self.setup.quality),
            rate: RATE,
            channels: CHANNELS,
            normalisation: match self.setup.normalise {
                true => Normalisation::Limited,
                false => Normalisation::Off,
            },
            direct: true,
        }
    }

    /// Sends a command, which the daemon only takes once it is signed in.
    fn send(&self, name: &str, fields: Value) {
        if let Some(link) = self.link.as_ref().filter(|_| self.signed_in) {
            log::debug!("soloist: sending {name} {fields}");
            link.outgoing.send(wire::command(name, fields)).ok();
        }
    }

    fn report(&self, event: PlaybackEvent) {
        self.events.send(event).ok();
    }
}

/// Whether `heard`, as the daemon names a collection, is the `wanted` one. The saved tracks go by
/// the account there.
fn same_context(wanted: &str, heard: &str) -> bool {
    wanted == heard || (wanted == crate::SAVED && heard.ends_with(":collection"))
}

/// What a daemon sends the brain.
enum Incoming {
    Event(Event),
    /// A line the daemon printed.
    Line(String),
    /// The daemon is gone, which is always the last thing sent.
    Gone(End),
}

/// How a daemon came to its end.
enum End {
    /// The brain let go of it.
    Closed,
    /// Its build is too old for Spotify's servers.
    Expired,
    /// The key or the program is missing, so the setup has to be done again.
    Unready,
    /// It could not start or stopped by itself.
    Failed,
}

/// One running daemon: commands go in as JSON text, its reports come back.
struct Link {
    outgoing: UnboundedSender<String>,
    incoming: UnboundedReceiver<Incoming>,
    task: JoinHandle<()>,
}

impl Link {
    /// Starts a daemon, after fetching the current build when `refresh` asks.
    fn open(setup: Setup, volume: u8, refresh: bool) -> Self {
        let (outgoing, asked) = unbounded_channel();
        let (reports, incoming) = unbounded_channel();
        let task = tokio::spawn(serve(setup, volume, refresh, asked, reports));
        Self {
            outgoing,
            incoming,
            task,
        }
    }

    /// Stops the daemon and waits until it has let go of the data folder.
    async fn close(self) {
        drop(self.outgoing);
        drop(self.incoming);
        self.task.await.ok();
    }
}

/// The next thing the daemon sends, or never when none runs.
async fn next(link: &mut Option<Link>) -> Incoming {
    match link {
        Some(link) => link
            .incoming
            .recv()
            .await
            .unwrap_or(Incoming::Gone(End::Failed)),
        None => std::future::pending().await,
    }
}

/// Runs one daemon from start to end, holding the data folder for as long as it lives.
async fn serve(
    setup: Setup,
    volume: u8,
    refresh: bool,
    mut asked: UnboundedReceiver<String>,
    reports: UnboundedSender<Incoming>,
) {
    let _running = tokio::select! {
        running = RUNNING.lock() => running,
        () = dropped(&mut asked) => return,
    };
    let end = daemon(setup, volume, refresh, &mut asked, &reports).await;
    reports.send(Incoming::Gone(end)).ok();
}

async fn daemon(
    setup: Setup,
    volume: u8,
    refresh: bool,
    asked: &mut UnboundedReceiver<String>,
    reports: &UnboundedSender<Incoming>,
) -> End {
    if refresh {
        let fetched = tokio::select! {
            fetched = binary::fetch() => fetched,
            () = dropped(asked) => return End::Closed,
        };
        if let Err(error) = fetched {
            log::warn!("soloist: cannot fetch the current build: {error:#}");
            return End::Failed;
        }
    }
    let prepared = tokio::task::spawn_blocking(move || prepare(setup)).await;
    let Ok(Some(key)) = prepared else {
        log::warn!("soloist: no api key is stored");
        return End::Unready;
    };
    let (volume, cache) = (volume.to_string(), CACHE_MB.to_string());
    let flags = [
        "--cache-size",
        cache.as_str(),
        "--initial-volume",
        volume.as_str(),
        "--ws",
        "127.0.0.1:0",
    ]
    .map(OsStr::new);
    let mut child = match launch(&key, &data(), &flags) {
        Ok(child) => child,
        Err(error) => {
            log::error!("soloist: {error:#}");
            return End::Unready;
        }
    };
    let mut lines = follow(&mut child, &key);
    let mut printing = true;

    let connecting = connect();
    tokio::pin!(connecting);
    let mut socket = loop {
        tokio::select! {
            socket = &mut connecting => match socket {
                Ok(socket) => break socket,
                Err(error) => {
                    log::warn!("soloist: {error:#}");
                    stop(&mut child).await;
                    return End::Failed;
                }
            },
            status = child.wait() => return ended(status),
            line = lines.recv(), if printing => match line {
                Some(line) => {
                    reports.send(Incoming::Line(line)).ok();
                }
                None => printing = false,
            },
            () = dropped(asked) => {
                stop(&mut child).await;
                return End::Closed;
            }
        }
    };

    loop {
        tokio::select! {
            frame = socket.next() => match frame {
                Some(Ok(Message::Text(text))) => match serde_json::from_str(text.as_str()) {
                    Ok(event) => {
                        reports.send(Incoming::Event(event)).ok();
                    }
                    Err(error) => log::debug!("soloist: cannot read a message: {error}"),
                },
                Some(Ok(_)) => {}
                Some(Err(_)) | None => {
                    // the socket goes when the daemon does
                    stop(&mut child).await;
                    return ended(child.wait().await);
                }
            },
            command = asked.recv() => match command {
                Some(command) => {
                    if let Err(error) = socket.send(Message::text(command)).await {
                        log::warn!("soloist: cannot send a command: {error}");
                    }
                }
                None => {
                    stop(&mut child).await;
                    return End::Closed;
                }
            },
            line = lines.recv(), if printing => match line {
                Some(line) => {
                    reports.send(Incoming::Line(line)).ok();
                }
                None => printing = false,
            },
            status = child.wait() => return ended(status),
        }
    }
}

/// Reads the key, clears the address a dead daemon left behind and writes the audio settings
/// the daemon reads at startup. `None` without a key. Blocking.
fn prepare(setup: Setup) -> Option<String> {
    let key = key()?;
    let data = data();
    for file in [WS_ADDR, WS_PORT] {
        std::fs::remove_file(data.join(file)).ok();
    }
    if let Err(error) = prefs::write(&data, setup.normalise, setup.gapless, setup.quality) {
        log::warn!("soloist: cannot write the audio settings: {error:#}");
    }
    Some(key)
}

/// Waits for the daemon to write down where its WebSocket listens and connects to it.
async fn connect() -> Result<Socket> {
    let data = data();
    let deadline = Instant::now() + STARTUP;
    loop {
        if let Some(address) = endpoint(&data)
            && let Ok((socket, _)) = tokio_tungstenite::connect_async(address).await
        {
            return Ok(socket);
        }
        ensure!(
            Instant::now() < deadline,
            "the daemon did not open its websocket"
        );
        tokio::time::sleep(POLL).await;
    }
}

fn endpoint(data: &Path) -> Option<String> {
    let address = std::fs::read_to_string(data.join(WS_ADDR)).ok()?;
    let port = std::fs::read_to_string(data.join(WS_PORT)).ok()?;
    let port: u16 = port.trim().parse().ok().filter(|port| *port != 0)?;
    Some(format!("ws://{}:{port}", address.trim()))
}

fn ended(status: std::io::Result<std::process::ExitStatus>) -> End {
    match status.ok().and_then(|status| status.code()) {
        Some(binary::EXPIRED) => End::Expired,
        code => {
            log::warn!("soloist: the daemon stopped with code {code:?}");
            End::Failed
        }
    }
}

/// Resolves once the brain has let go of the daemon. Commands sent before the daemon can take
/// them are dropped, and the brain sends none before the daemon signs in.
async fn dropped(asked: &mut UnboundedReceiver<String>) {
    while asked.recv().await.is_some() {}
}

/// The daemon's volume for a linear gain. It attenuates on Spotify's cubic curve, so the cube
/// root gives back the gain Sonora asked for.
fn percent(gain: f32) -> u8 {
    (gain.clamp(0., 1.).cbrt() * 100.).round() as u8
}

fn millis(position: Duration) -> u64 {
    u64::try_from(position.as_millis()).unwrap_or(u64::MAX)
}

/// The encoding of the offer the daemon is asked for at a level.
fn offered(quality: Quality) -> Option<Encoding> {
    let level = quality.within(QUALITIES);
    QUALITIES
        .iter()
        .find(|offer| offer.quality == level)
        .map(|offer| offer.encoding)
}

#[cfg(test)]
mod tests {
    use super::{Seen, Window};

    #[test]
    fn asks_once_for_the_rest_of_a_list_that_was_cut() {
        let list = |count: usize| (0..count).map(|n| n.to_string()).collect::<Vec<_>>();
        let mut window = Window::default();
        assert_eq!(window.see("a", &list(3)), Seen::Whole);
        assert_eq!(window.see("a", &list(10)), Seen::Cut);
        assert_eq!(window.see("a", &list(60)), Seen::Whole, "the answer");
        assert_eq!(window.see("a", &list(10)), Seen::Again);
        assert_eq!(window.see("b", &list(10)), Seen::Cut, "another song plays");
        assert_eq!(
            window.see("b", &list(10)),
            Seen::Whole,
            "there are just ten"
        );
        assert_eq!(window.see("b", &list(10)), Seen::Again);
    }
}
