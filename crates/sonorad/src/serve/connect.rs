//! Spotify Connect: what the account's other devices play and ask of this one, and what this one tells them.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, anyhow};
use music::Track;
use music::connect::{
    Collection, Command, Connect, Device, DeviceKind, Event, Jam, QueuedTrack, Request, Roster,
    Snapshot, Start,
};
use serde::Serialize;

use super::api::show_jam_link;
use super::dto::dto;
use super::lists::{liked_newest_first, playable};
use super::{App, Inner, Repeat, Status, locked, ms, since_start};
use crate::tv_volume::TvVolume;

/// How long Soloist may be off the device list before this device lists itself again.
const SOLOIST_GONE: Duration = Duration::from_secs(15);
/// How long after a play started here the device list may still say another device plays:
/// Spotify takes a moment to move playback, and a report from before would show the phone's song
/// again.
const LOCAL_GRACE: Duration = Duration::from_secs(4);
/// How long the song another device plays may take to read. The Spotify Connect loop waits on it.
const REMOTE_READ: Duration = Duration::from_secs(3);
/// How long after a start sent to Soloist the same start coming back is its refusal.
const SENT_START: Duration = Duration::from_secs(10);
/// How long playback asked for from another device may take to come before that is said to have failed.
const MOVE_PATIENCE: Duration = Duration::from_secs(8);
/// How long after a Jam is started here the end of the one before may still be told.
const JAM_OVERLAP: Duration = Duration::from_secs(4);
/// The waits before a Spotify Connect start that failed is tried again. Right after a restart or
/// a wake from standby the network can be gone a while (2026-12-01: resets for ~40 s).
const START_RETRIES: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];

#[derive(Clone, Debug, Serialize)]
pub(super) struct RemoteDto {
    /// The device's name on the account's device list.
    pub(super) device: String,
    /// phone | computer | tablet | speaker | tv | console | car | other
    pub(super) kind: &'static str,
}

/// Playback on another of the account's devices, shown here as if it played here and steered from
/// here: the TV shows what the phone plays, and its controls steer the phone.
pub(super) struct Remote {
    pub(super) device: Device,
    pub(super) state: Arc<Snapshot>,
    /// When it was last reported.
    pub(super) heard: SystemTime,
    /// The song playing there and the one after it, as read from Spotify.
    pub(super) track: Option<Track>,
    pub(super) next: Option<Track>,
    pub(super) liked: bool,
}

impl Remote {
    pub(super) fn track_id(&self) -> Option<&str> {
        self.track.as_ref().and_then(|t| t.id.as_deref())
    }

    /// Writes this playback over `status`. A song that could not be read leaves the status as it
    /// was, since there would be nothing to draw.
    pub(super) fn show(&self, status: &mut Status) {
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
pub(super) struct JamMemberDto {
    /// Stable across updates, so the UI can tell who joined or left.
    pub(super) id: String,
    pub(super) name: String,
    pub(super) image: Option<String>,
    host: bool,
    pub(super) you: bool,
}

impl App {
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
    pub(super) fn steer(&self, command: Command) -> bool {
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
    pub(super) fn remote_device(&self) -> Option<Device> {
        let inner = self.lock();
        let remote = inner.remote.as_ref().filter(|r| r.track.is_some())?;
        Some(remote.device.clone())
    }

    /// Marks a play started here: the playback shown from elsewhere goes, and reports of it from
    /// before the play are not shown again (`LOCAL_GRACE`).
    pub(super) fn play_here(inner: &mut Inner) {
        inner.remote = None;
        inner.local_at = Some(Instant::now());
    }

    /// With Soloist, it is the TV on the account's device list (named like this device): once it
    /// is signed in, this device leaves the list, so the phone shows one TV, and only watches what
    /// plays elsewhere (`on_roster`); when Soloist has not been signed in for `SOLOIST_GONE`, this
    /// device comes back, so the TV never drops off the list.
    pub(super) async fn one_device(self: Arc<Self>, link: Arc<Connect>) {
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

    /// Asks for the playback of the device shown to come here, as picking the TV on it does, and
    /// says so when it did not.
    pub(super) fn move_here(self: &Arc<Self>) -> Result<()> {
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

    /// Another device started playback here: a UI on screen opens the full-screen player. The
    /// Mareea is never launched for it, so a play from Spotify while the TV shows something
    /// else only plays.
    pub(super) fn show_player(&self) {
        let _ = self.tx.send(r#"{"open":"player"}"#.to_owned());
    }

    pub(super) async fn on_connect(self: &Arc<Self>, event: Event) {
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

    pub(super) async fn remote(self: &Arc<Self>, command: Command) {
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

    /// Lists this device in Spotify's apps, or takes it off the list.
    pub(super) fn list_in_connect(&self, on: bool) {
        if let Some(link) = &self.link {
            link.send(Request::Enable(on));
        }
    }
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

pub(super) fn queued(track: &Track) -> Option<QueuedTrack> {
    track.id.clone().map(|id| QueuedTrack::new(id, false))
}

/// What this device tells Spotify Connect about its playback.
pub(super) fn snapshot(inner: &Inner) -> Option<Snapshot> {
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
