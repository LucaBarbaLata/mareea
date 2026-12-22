//! What Home, the genres and the listener's library hold, kept and read again behind.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use music::GenreItem;

use super::dto::{
    GenreDto, ItemDto, PlaylistDto, SavedDto, SectionDto, item, playlist, sections, shelf_json,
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
    pub(super) fn saves_moved(self: &Arc<Self>, what: Saves) {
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
        if let Some((_, list)) = locked(&self.library).as_mut() {
            change(Arc::make_mut(list));
        }
        let _ = self.tx.send(r#"{"list":"playlists"}"#.to_owned());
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
