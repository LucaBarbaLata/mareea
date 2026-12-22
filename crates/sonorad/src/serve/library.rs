//! What Home, the genres and the listener's library hold, kept and read again behind.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use music::{GenreItem, PinOutcome};

use super::api::told;
use super::dto::{
    GenreDto, ItemDto, Mark, PlaylistDto, SavedDto, SectionDto, item, playlist, sections,
    shelf_json,
};
use super::lists::list_key;
use super::{App, LIST_FRESH, Saved, locked, look};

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
/// How long the first look at the home feed waits for this run's read before it takes the one the
/// last run stashed: Home changes every day, so the stashed one is only for a slow or failed read.
const HOME_WAIT: Duration = Duration::from_millis(1500);
/// How long after Spotify says a playlist or the library changed it is read again: an edit of
/// several songs is said once for each.
const CHANGE_SETTLE: Duration = Duration::from_secs(1);

/// How long what Spotify's own list of the library said holds: long enough for the shelves that are
/// read together.
const MARKS_FRESH: Duration = Duration::from_secs(5);
/// How long a shelf waits for that list before it goes without.
const MARKS_WAIT: Duration = Duration::from_secs(4);

/// What the Library keeps besides the playlists.
#[derive(Clone, Copy)]
pub(super) enum Saves {
    Albums,
    Artists,
}

impl Saves {
    /// Where the UI asks for them, and what it is told when they changed.
    pub(super) fn path(self) -> &'static str {
        match self {
            Self::Albums => "albums",
            Self::Artists => "artists",
        }
    }

    /// What one of them is called in a uri.
    fn kind(self) -> &'static str {
        match self {
            Self::Albums => "album",
            Self::Artists => "artist",
        }
    }
}

fn uri(kind: &str, id: &str) -> String {
    format!("spotify:{kind}:{id}")
}

impl App {
    /// The library's playlists, at once when they are kept: read again in the background unless
    /// fresh, and when that read differs the UIs are told (`{"list":"playlists"}`). Nothing kept:
    /// a fresh read. Either way, playlists without a picture get their mosaics afterwards.
    pub(super) async fn library(self: &Arc<Self>) -> Result<Arc<Vec<PlaylistDto>>> {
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
    pub(super) async fn library_again(self: &Arc<Self>, shown: Arc<Vec<PlaylistDto>>) {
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

    /// Which change to the library made here was the last.
    fn turn(&self) -> u64 {
        self.library_turn.load(Ordering::Acquire)
    }

    /// Counts a change made here, once Spotify took it.
    fn turned(&self) {
        self.library_turn.fetch_add(1, Ordering::AcqRel);
    }

    /// Keeps what a read brought that began at `turn`; answers what was kept instead when the library
    /// was changed here meanwhile.
    fn keep_read<T>(
        &self,
        turn: u64,
        slot: &Mutex<Option<(Instant, Arc<T>)>>,
        read: Arc<T>,
    ) -> Arc<T> {
        let mut kept = locked(slot);
        match kept.as_ref() {
            Some((_, now)) if self.turn() != turn => now.clone(),
            _ => {
                *kept = Some((Instant::now(), read.clone()));
                read
            }
        }
    }

    /// What Spotify's own list of the library says of everything in it, by uri. None when it cannot
    /// be had: what a shelf knew from before stands then.
    async fn marks(&self) -> Option<Arc<HashMap<String, Mark>>> {
        let mut kept = self.marks.lock().await;
        let turn = self.turn();
        if kept
            .0
            .is_some_and(|(at, of)| of == turn && at.elapsed() < MARKS_FRESH)
        {
            return Some(kept.1.clone());
        }
        let targets = match tokio::time::timeout(MARKS_WAIT, self.api.pin_targets()).await {
            Ok(Ok(targets)) => targets?,
            Ok(Err(error)) => {
                log::warn!("serve: cannot read the pins: {error:#}");
                return None;
            }
            Err(_) => {
                log::warn!("serve: the pins took too long");
                return None;
            }
        };
        let marks: HashMap<String, Mark> = targets
            .into_iter()
            .zip(0..)
            .map(|(target, at)| {
                let mark = Mark {
                    pinned: target.pinned,
                    recent: Some(at),
                };
                (target.uri, mark)
            })
            .collect();
        *kept = (Some((Instant::now(), turn)), Arc::new(marks));
        Some(kept.1.clone())
    }

    /// Pins something of the library, or no longer. The UIs have it at once, and again with its place
    /// among the others once the library was read again.
    pub(super) async fn pin(&self, kind: &str, id: &str, pinned: bool) -> Result<()> {
        let saves = match kind {
            "playlist" => None,
            "album" => Some(Saves::Albums),
            "artist" => Some(Saves::Artists),
            _ => bail!("Only playlists, albums and artists can be pinned"),
        };
        match self.api.set_pinned(&uri(kind, id), pinned).await? {
            PinOutcome::Updated => {}
            PinOutcome::LimitReached => {
                return Err(told("Spotify takes no more pins. Unpin something first."));
            }
            PinOutcome::Outside => return Err(told("Only what is in your library can be pinned")),
        }
        log::info!(
            "serve: a {kind} is {}",
            if pinned { "pinned" } else { "no longer pinned" }
        );
        match saves {
            None => self.library_now(|lists| {
                for list in lists.iter_mut().filter(|p| p.id == id) {
                    list.mark.pinned = pinned;
                }
            }),
            Some(what) => {
                self.turned();
                if let Some((_, list)) = locked(self.saves(what)).as_mut() {
                    for saved in Arc::make_mut(list).iter_mut().filter(|s| s.id == id) {
                        saved.mark.pinned = pinned;
                    }
                }
                self.list_moved(what.path());
            }
        }
        self.library_moved(None);
        Ok(())
    }

    /// Tells the UIs that a list they may have differs from what they were answered.
    fn list_moved(&self, path: &str) {
        let _ = self
            .tx
            .send(serde_json::json!({ "list": path }).to_string());
    }

    pub(super) fn saves(&self, what: Saves) -> &Mutex<Option<Saved>> {
        match what {
            Saves::Albums => &self.albums,
            Saves::Artists => &self.artists,
        }
    }

    /// The saved albums or followed artists, at once when they are kept, as `library` answers the
    /// playlists.
    pub(super) async fn saved(self: &Arc<Self>, what: Saves) -> Result<Arc<Vec<SavedDto>>> {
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
    pub(super) async fn read_saved(&self, what: Saves) -> Result<Arc<Vec<SavedDto>>> {
        let turn = self.turn();
        let read = async {
            match what {
                Saves::Albums => self.read_albums().await,
                Saves::Artists => self.read_artists().await,
            }
        };
        let (list, marks) = tokio::join!(read, self.marks());
        let mut list = list?;
        list.sort_by_key(|(at, _)| std::cmp::Reverse(at.unwrap_or(i64::MIN)));
        let before = locked(self.saves(what))
            .as_ref()
            .map(|(_, list)| list.clone());
        for (_, saved) in &mut list {
            saved.mark = match &marks {
                Some(marks) => marks.get(&uri(what.kind(), &saved.id)).copied(),
                None => before
                    .iter()
                    .flat_map(|list| list.iter())
                    .find(|old| old.id == saved.id)
                    .map(|old| old.mark),
            }
            .unwrap_or_default();
        }
        let list: Arc<Vec<SavedDto>> = Arc::new(list.into_iter().map(|(_, saved)| saved).collect());
        Ok(self.keep_read(turn, self.saves(what), list))
    }

    /// The saved albums and when each was saved.
    async fn read_albums(&self) -> Result<Vec<(Option<i64>, SavedDto)>> {
        let albums = self.api.saved_albums().await?.into_iter().map(|album| {
            let saved = SavedDto {
                id: album.id,
                name: album.name,
                artists: album.artists,
                cover: album.cover,
                mark: Mark::default(),
            };
            (album.added_at, saved)
        });
        Ok(albums.collect())
    }

    /// The followed artists and since when.
    async fn read_artists(&self) -> Result<Vec<(Option<i64>, SavedDto)>> {
        let artists = self.api.saved_artists().await?.into_iter().map(|artist| {
            let saved = SavedDto {
                id: artist.id,
                name: artist.name,
                artists: String::new(),
                cover: artist.cover,
                mark: Mark::default(),
            };
            (artist.added_at, saved)
        });
        Ok(artists.collect())
    }

    /// Has them read again after a change made here.
    pub(super) fn saves_moved(self: &Arc<Self>, what: Saves) {
        self.turned();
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
    pub(super) fn playlist_name(&self, id: &str) -> String {
        locked(&self.library)
            .as_ref()
            .and_then(|(_, shelf)| shelf.iter().find(|p| p.id == id).map(|p| p.name.clone()))
            .unwrap_or_else(|| "this playlist".to_owned())
    }

    /// Changes the kept library as a change made here will come back from Spotify, so the UIs have it
    /// at once and not only after the next read.
    pub(super) fn library_now(&self, change: impl FnOnce(&mut Vec<PlaylistDto>)) {
        self.turned();
        if let Some((_, list)) = locked(&self.library).as_mut() {
            change(Arc::make_mut(list));
        }
        self.list_moved("playlists");
    }

    /// Has the library read again in a moment, and the playlist that changed in it.
    pub(super) fn library_moved(&self, playlist: Option<String>) {
        locked(&self.edited)
            .get_or_insert_default()
            .extend(playlist);
        self.editing.notify_one();
    }

    /// Reads again what Spotify says was changed, here or in another app: the playlists that are
    /// kept, and the library, whose cards count their songs. The UIs are told of what differs, so a
    /// page that is up is drawn again. What plays from a playlist stays the queue it started as.
    pub(super) async fn keep_up(self: Arc<Self>) {
        loop {
            self.editing.notified().await;
            tokio::time::sleep(CHANGE_SETTLE).await;
            let Some(edited) = locked(&self.edited).take() else {
                continue; // read with the change before
            };
            self.marks.lock().await.0 = None;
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
    pub(super) async fn read_library(&self) -> Result<Arc<Vec<PlaylistDto>>> {
        let turn = self.turn();
        let (fresh, marks) = tokio::join!(self.api.playlists(), self.marks());
        let fresh = fresh?;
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
                if let Some(mark) = marks
                    .as_ref()
                    .and_then(|all| all.get(&uri("playlist", &p.id)))
                {
                    p.mark = *mark;
                }
                if let Some(old) = known.get(p.id.as_str()) {
                    if marks.is_none() {
                        p.mark = old.mark;
                    }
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
        Ok(self.keep_read(turn, &self.library, list))
    }

    /// Draws the mosaic of every kept playlist without a picture (the covers of its first
    /// albums), one playlist after another in the background, then tells the UIs the library
    /// changed. Only one round runs at a time.
    pub(super) fn fill_mosaics(self: &Arc<Self>) {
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
    pub(super) fn forget_liked(self: &Arc<Self>) {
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

    /// The home feed, at once when it is kept (read again in the background once it is
    /// `HOME_FRESH` old; the UI gets the new one the next time it starts), else a fresh read.
    pub(super) async fn home(self: &Arc<Self>) -> Result<Arc<Vec<SectionDto>>> {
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
    pub(super) async fn read_home(&self) -> Result<Arc<Vec<SectionDto>>> {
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
    pub(super) async fn genres(self: &Arc<Self>) -> Result<Arc<Vec<ItemDto>>> {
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
    pub(super) async fn read_genres(&self) -> Result<Arc<Vec<ItemDto>>> {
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
    pub(super) async fn genre(&self, id: &str) -> Result<Arc<GenreDto>> {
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
}
