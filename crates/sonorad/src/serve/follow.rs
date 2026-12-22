//! Keeping the queue and Spotify's Soloist, which has a queue of its own, at one.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use music::Track;
use music::connect::{Collection, Command, QueuedTrack, Request, Snapshot, Start};

use super::lists::place_of;
use super::queue::within;
use super::{App, Inner, Repeat, locked};

/// How often it is checked whether the TV slept, and by how much the wall clock has to be ahead of the
/// monotonic one, which stands still meanwhile, for that. Longer than what has the dealer connect again
/// (`SUSPENDED` in librespot-core), which brings what plays now.
const WAKE_LOOK: Duration = Duration::from_secs(2);
const ASLEEP: Duration = Duration::from_secs(60);
/// How long after a play from the TV its shuffle and repeat hold against the ones Soloist last
/// played with, which it reports as it starts.
const ASSERT: Duration = Duration::from_secs(4);
/// How many songs to come Soloist is given (`hand_on`).
const HANDED_ON: usize = 50;

/// What Soloist said comes after `track`: the songs queued by hand, then the rest.
#[derive(Clone)]
pub(super) struct Listed {
    pub(super) track: String,
    pub(super) queued: Vec<String>,
    pub(super) upcoming: Vec<String>,
}

impl App {
    /// Starts `track` inside `context` on Soloist over Spotify Connect, as a phone does, for the
    /// soloist crate (`soloist::start_inside`). Says whether Soloist is there to be asked.
    pub(super) fn start_on_soloist(&self, track: &str, context: &str) -> bool {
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

    /// Drops the playback shown from another device once the TV wakes up. It is from before the TV
    /// slept (last night's song stood there as playing on the phone), and what plays now
    /// comes as soon as Spotify is connected again.
    pub(super) async fn forget_asleep(self: Arc<Self>) {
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

    /// Whether Soloist orders what comes next: it plays inside the queue's collection, or took the
    /// queue itself.
    pub(super) fn ordered(&self, inner: &Inner) -> bool {
        let own = inner.index < inner.queue.len().saturating_sub(inner.radio);
        self.soloist && own && (inner.context.is_some() || inner.foreign.is_some() || inner.handed)
    }

    /// Sends Soloist a command over Spotify Connect, as a phone does, when it plays what is shown
    /// here, so it and every app of the account have the change too.
    pub(super) fn tell_soloist(&self, inner: &Inner, command: Command) {
        if !self.soloist || inner.remote.is_some() || inner.status.state == "idle" {
            return;
        }
        if let (Some(link), Some(device)) = (&self.link, self.soloist_device()) {
            link.send(Request::Control(device, command));
        }
    }

    pub(super) fn soloist_device(&self) -> Option<String> {
        locked(&self.roster_devices)
            .iter()
            .find(|d| d.name == self.device_name)
            .map(|d| d.id.clone())
    }

    /// Soloist's shuffle or repeat changed, or what it lists next (`soloist::follow_order`).
    pub(super) async fn follow_order(self: &Arc<Self>, order: soloist::Order) {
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
    pub(super) fn hand_on(&self) -> bool {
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

    /// Soloist plays a track one of Spotify's apps started on it (a song picked on the phone, with
    /// Soloist as the device that plays): sonorad follows it, and the load joins the track already
    /// playing (`soloist::follow_picks`). In Liked Songs, a playlist or an album, the queue becomes
    /// that, read here. Any other list, such as an artist's songs, only Spotify knows: the queue
    /// becomes what Soloist lists after the track (`Inner::foreign`).
    pub(super) async fn follow_pick(self: &Arc<Self>, pick: soloist::Pick) {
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
