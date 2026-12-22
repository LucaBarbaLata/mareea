//! The track lists the UI shows and plays from, and the songs known on their own.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use music::{MusicApi, RadioSeed, Track};

use super::dto::{SearchDto, dto, playlist};
use super::{App, LIST_FRESH, LISTS, locked};

/// How long a track list the UI was shown is kept: to play from it, and to answer the next look at
/// it at once while it is read again.
const LIST_KEEP: Duration = Duration::from_secs(60 * 60);
/// How many songs' radios are remembered as the playlists they are.
const RADIOS: usize = 200;
/// How many songs read on their own (another device's queue) are kept; past that all go.
const SONGS_KEPT: usize = 500;

impl App {
    /// The track `id` as it is known here, else read from Spotify.
    pub(super) async fn find_track(&self, id: &str) -> Result<Track> {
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

    /// Reads a collection's tracks fresh and keeps the playable ones for `play`.
    /// Moves the song `id`, just added at the end of a playlist, up to `row`.
    pub(super) async fn last_to(&self, playlist: &str, id: &str, row: usize) -> Result<()> {
        let list = self.api.playlist_tracks(playlist).await?;
        let seen: Vec<String> = list.into_iter().filter_map(|track| track.id).collect();
        let last = seen.len().saturating_sub(1);
        if seen.last().map(String::as_str) != Some(id) {
            return Err(anyhow!("it is not the last one there"));
        }
        let mut wanted = seen.clone();
        wanted[row.min(last)..].rotate_right(1);
        match row < last {
            true => self.api.reorder_playlist(playlist, &seen, &wanted).await,
            false => Ok(()),
        }
    }

    pub(super) async fn fetch_list(&self, kind: &str, id: &str) -> Result<Arc<Vec<Track>>> {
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

    /// A song's radio, the song first, as Spotify's "Go to song radio" plays it, or that of a whole
    /// `album:<id>`, `playlist:<id>` or `artist:<id>`. It is a playlist of Spotify's, kept in `radios` so
    /// it plays as one.
    pub(super) async fn radio(&self, id: &str) -> Result<Vec<Track>> {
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
    pub(super) async fn list(&self, kind: &str, id: &str) -> Result<Arc<Vec<Track>>> {
        if kind == "recent" {
            return Ok(self.recent());
        }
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
    pub(super) async fn page_list(
        self: &Arc<Self>,
        kind: &'static str,
        id: &str,
    ) -> Result<Arc<Vec<Track>>> {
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
    pub(super) fn unshelve(&self, kind: &str, id: &str) -> Option<Arc<Vec<Track>>> {
        let key = list_key(kind, id);
        let stashed = locked(&self.stashed_lists).remove(&key)?;
        locked(&self.lists).insert(key, (Instant::now(), stashed.clone()));
        Some(stashed)
    }

    /// Reads a kept list again in the background; when it differs from `shown`, what the UIs
    /// were answered, they are told (`{"list":"<path>"}`) to ask again.
    pub(super) fn read_again(
        self: &Arc<Self>,
        kind: &'static str,
        id: String,
        shown: Arc<Vec<Track>>,
    ) {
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
    pub(super) fn keep(&self, key: String, list: Vec<Track>) -> Arc<Vec<Track>> {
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

    /// The page `page` of the results of one kind, only what earlier pages did not have. The songs
    /// also go after the ones kept for `q`, so what plays from the search goes on into them.
    pub(super) async fn search_on(&self, q: &str, kind: &str, page: usize) -> Result<SearchDto> {
        let mut more = SearchDto::default();
        match kind {
            "tracks" => {
                let before = self.list("search", q).await?;
                let mut known: HashSet<String> =
                    before.iter().filter_map(|t| t.id.clone()).collect();
                let mut found = playable(self.api.search_page(q, page).await?);
                found.retain(|t| t.id.clone().is_some_and(|id| known.insert(id)));
                more.tracks = found.iter().map(dto).collect();
                if !found.is_empty() {
                    self.keep(
                        list_key("search", q),
                        before.iter().cloned().chain(found).collect(),
                    );
                }
            }
            "albums" => more.albums = self.api.search_albums_page(q, page).await?,
            "artists" => more.artists = self.api.search_artists_page(q, page).await?,
            "playlists" => {
                let found = self.api.search_playlists_page(q, page).await?;
                more.playlists = found.iter().map(playlist).collect();
            }
            other => return Err(anyhow!("a search finds no `{other}`")),
        }
        Ok(more)
    }

    /// The tracks `ids`, in order, leaving out the ones that cannot be read or played. What is not
    /// known here is read from Spotify in one request.
    pub(super) async fn resolve(&self, ids: Vec<String>) -> Vec<Track> {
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
}

/// The tracks that can be played, in order.
pub(super) fn playable(list: Vec<Track>) -> Vec<Track> {
    list.into_iter()
        .filter(|track| track.playable && track.id.is_some())
        .collect()
}

/// Liked Songs the way Spotify lists them: the most recently added first, undated ones last.
/// Every place that lists or plays them goes through this, so queue indexes match the list.
pub(super) async fn liked_newest_first(api: &dyn MusicApi) -> Result<Vec<Track>> {
    Ok(newest_first(api.saved_tracks().await?))
}

/// Liked Songs in the order `liked_newest_first` lists them.
pub(super) fn newest_first(mut list: Vec<Track>) -> Vec<Track> {
    list.sort_by_key(|track| std::cmp::Reverse(track.added_at.unwrap_or(i64::MIN)));
    list
}

/// Whether two reads of a list hold the same songs in the same order, added at the same times.
pub(super) fn same_tracks(a: &[Track], b: &[Track]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.id == y.id && x.added_at == y.added_at)
}

/// Where a collection's list is kept: `kind:id`, the query standing in for the id of a search.
pub(super) fn list_key(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

/// Whether the list kept under `key` stays however old it gets and whatever else is read: Liked
/// Songs, the longest and the most opened. Walking Home had the UI read ahead the lists of the cards
/// it passed (`prefetch` in app.js), which pushed it out of `LISTS`, and opening it then waited
/// 1-1.5 s for Spotify (trace on the TV, 2026-12-16). A page still has it read again behind.
pub(super) fn lasting(key: &str) -> bool {
    key == "liked:"
}

/// Where `track` is in `list`: at `index`, where the UI saw it, or else the closest to there.
pub(super) fn place_of(list: &[Track], index: usize, track: &str) -> Option<usize> {
    (0..list.len())
        .filter(|at| list[*at].id.as_deref() == Some(track))
        .min_by_key(|at| at.abs_diff(index))
}
