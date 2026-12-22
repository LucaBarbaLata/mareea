//! The stash: what a run keeps on disk for the next to start warm (`crate::stash` reads and writes it).

use std::sync::Arc;
use std::time::{Duration, Instant};

use music::Track;
use serde::{Deserialize, Serialize};

use super::dto::{ItemDto, PlaylistDto, SavedDto, SectionDto};
use super::lists::{lasting, list_key};
use super::releases::Releases;
use super::words::LyricsDto;
use super::{App, LISTS, LYRICS_KEPT, Sheet, locked};

/// How often a running sonorad stashes what it read, when that changed (`stash_now`), so a TV
/// switched off with the app open loses little.
const STASH_EVERY: Duration = Duration::from_secs(5 * 60);

/// What a run stashes on disk for the next (`crate::stash`): what it read from Spotify, as the UI
/// gets it, so the next run answers at once and reads it again behind (`App::unstash`). Lists of
/// searches, radios and single songs are left out.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stash {
    pub(super) home: Option<Arc<Vec<SectionDto>>>,
    pub(super) genres: Option<Arc<Vec<ItemDto>>>,
    pub(super) library: Option<Arc<Vec<PlaylistDto>>>,
    pub(super) albums: Option<Arc<Vec<SavedDto>>>,
    pub(super) artists: Option<Arc<Vec<SavedDto>>>,
    /// Track lists by `list_key`, the latest read first.
    pub(super) lists: Vec<(String, Arc<Vec<Track>>)>,
    /// Lyrics sheets, the latest first.
    pub(super) lyrics: Vec<Arc<LyricsDto>>,
    /// Recently played, which is read from nowhere else.
    pub(super) recent: Arc<Vec<Track>>,
    pub(super) releases: Arc<Releases>,
}

impl App {
    /// Stops what plays on the TV, takes this device off the account's device list, closes the
    /// app if it still runs and ends sonorad with 0, which `bin/start.sh` takes as the end:
    /// Soloist ends with it and the script stops its PulseAudio. What another device plays goes
    /// on. Only the first call does anything.
    /// Takes what the last run stashed, when it was this account's: the home feed and the track
    /// lists aside, for a UI to get at once while they are read again (`home`, `page_list`); the
    /// rest as if this run had read it, which the read-ahead then reads again; the liked songs'
    /// hearts from the stashed Liked Songs until then.
    pub(super) fn unstash(&self, found: crate::stash::Found<Stash>) {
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
            recent,
            releases,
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
        *locked(&self.recent) = recent;
        *locked(&self.releases) = releases;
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
    pub(super) fn stash(&self) -> Stash {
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
            recent: self.recent(),
            releases: locked(&self.releases).clone(),
        }
    }

    /// Writes the stash for the next run, unless it is the one written last; one write at a time.
    pub(super) async fn stash_now(self: &Arc<Self>, why: &'static str) {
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
    pub(super) async fn stash_every(self: Arc<Self>) {
        loop {
            tokio::time::sleep(STASH_EVERY).await;
            self.stash_now("every few minutes").await;
        }
    }
}

/// Starts reading the last run's stash beside Spotify's sign-in, for `run` to take.
pub fn read_stash() -> std::thread::JoinHandle<Option<crate::stash::Found<Stash>>> {
    std::thread::spawn(crate::stash::read::<Stash>)
}

/// Whether the list kept under `key` goes in the stash: a collection's, not a search's, a radio's
/// or a single song's.
fn stashable(key: &str) -> bool {
    ["liked:", "playlist:", "album:", "artist:"]
        .iter()
        .any(|kind| key.starts_with(kind))
}
