//! The queue: what plays, what comes next, and what the player says of it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use logic::station;
use music::connect::{Collection, Command};
use music::{PlaybackEvent, Track};

use super::api::told;
use super::dto::{TrackDto, dto};
use super::lists::{place_of, playable};
use super::sleep::Sleep;
use super::{App, Failures, Inner, Repeat, locked, ms};

/// How many songs in a row that cannot be played stop the queue (with no network every one of them
/// fails at once), and how long each waits before the next is tried. As in Sonora.
const FAILURE_LIMIT: usize = 3;
const FAILURE_WAIT: Duration = Duration::from_secs(1);
/// How near its start a song that was further in has to be to have started over.
const REPEATED: Duration = Duration::from_secs(10);
/// With how many tracks left after the current one autoplay adds more (`top_up`). Late, so a
/// queue shows its own songs until near its end; one ahead, so a skip does not outrun the read.
const AUTOPLAY_AHEAD: usize = 1;
/// How long after a song of a list only Spotify knows was loaded Soloist may take to list the rest.
const FOREIGN_SETTLE: Duration = Duration::from_secs(5);

impl App {
    /// Plays `list` from `index`, in `context` or, when Spotify alone knows it, `foreign`. `shuffle`, when given, goes with the play: set on its own before it,
    /// it would go to the phone while that plays.
    pub(super) fn start(
        &self,
        list: Vec<Track>,
        index: usize,
        context: Option<Collection>,
        foreign: Option<String>,
        shuffle: Option<bool>,
    ) -> Result<()> {
        let list = playable(list);
        if list.is_empty() {
            return Err(told("Nothing here can be played"));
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
    pub(super) fn load_at(&self, inner: &mut Inner, at: Duration, play: bool) -> Result<()> {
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
    pub(super) fn resume(&self) -> Result<()> {
        let mut inner = self.lock();
        if inner.unloaded {
            return self.load_current(&mut inner);
        }
        drop(inner);
        self.player.play();
        Ok(())
    }

    pub(super) fn halt(&self) {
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

    /// Tells the engine which track comes next ("Up next"), so it goes on to it without a gap:
    /// librespot fetches it ahead, Soloist gets it on its own queue near the end of this one, so it
    /// never goes on to a track of its own choosing (Spotify's order, shuffle or autoplay). Asked
    /// again whenever what comes next changes.
    pub(super) fn line_up(&self, inner: &Inner) {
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
    pub(super) async fn top_up(&self) {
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

    pub(super) fn step(&self, forward: bool) -> Result<()> {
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
    pub(super) fn jump(&self, index: usize, track: Option<&str>) -> Result<()> {
        let mut inner = self.lock();
        let index = match track {
            Some(track) => place_of(&inner.queue, index, track),
            None => Some(index).filter(|at| *at < inner.queue.len()),
        }
        .ok_or_else(|| told("That song is no longer in the queue"))?;
        // queued songs jumped over are gone by; jumping back, a new one goes right after the jump
        inner.queued = match index > inner.index {
            true => inner.queued.saturating_sub(index - inner.index),
            false => 0,
        };
        inner.index = index;
        self.load_current(&mut inner)
    }

    pub(super) fn set_shuffle(&self, on: bool) {
        let mut inner = self.lock();
        if inner.shuffle == on {
            return;
        }
        self.tell_soloist(&inner, Command::Shuffle(on));
        self.apply_shuffle(&mut inner, on);
    }

    pub(super) fn apply_shuffle(&self, inner: &mut Inner, on: bool) {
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
    pub(super) fn enqueue(&self, track: Track, next: bool) {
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
    pub(super) fn queue_up(&self, track: Track, next: bool) {
        let id = track.id.clone();
        let first = self.lock().queued == 0;
        self.enqueue(track, next);
        let inner = self.lock();
        if let Some(id) = id.filter(|_| self.ordered(&inner) && (first || !next)) {
            let added_by = None;
            self.tell_soloist(&inner, Command::Enqueue { id, added_by });
        }
    }

    pub(super) fn set_repeat(&self, repeat: Repeat) {
        let mut inner = self.lock();
        if inner.repeat != repeat {
            self.tell_soloist(&inner, Command::Repeat(repeat.remote()));
        }
        self.apply_repeat(&mut inner, repeat);
    }

    pub(super) fn apply_repeat(&self, inner: &mut Inner, repeat: Repeat) {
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

    pub(super) fn on_event(self: &Arc<Self>, event: PlaybackEvent) {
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
}

/// The collection the current track plays in, in its own order, so Soloist starts it inside and
/// the account's other apps show what comes next. None for a track queued by hand or added by
/// autoplay. Soloist shuffles and repeats it by itself.
pub(super) fn within(inner: &Inner) -> Option<&Collection> {
    let id = inner.queue.get(inner.index)?.id.as_ref()?;
    let own = inner.index < inner.queue.len().saturating_sub(inner.radio);
    let follows = own && !inner.extra.contains(id);
    inner.context.as_ref().filter(|_| follows)
}

/// The track that plays after the current one; none on repeat one or at the end of the queue.
pub(super) fn upcoming(inner: &Inner) -> Option<&Track> {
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
