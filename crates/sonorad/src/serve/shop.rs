//! A made-up Spotify for the tests, and for looking at the UI without an account (`tests::on_made_up_music`):
//! a small library that remembers what is changed in it, and a player that only notes what it is asked.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use music::{
    Album, AlbumCatalogue, AlbumDetail, Artist, ArtistCatalogue, ArtistFacts, ArtistProfile,
    ArtistRef, Genre, GenreDetail, GenreItem, GenreSection, HomeFeed, MediaKind, MusicApi,
    PinOutcome, PinTarget, PinTargetKind, Player, Playlist, PlaylistDetail, ReleaseType,
    SavedArtist, Track, UserDetail, UserProfile,
};

use super::locked;

/// What the player was asked, in order: `load a`, `hold a` (loaded paused), `play`, `pause`, `seek 0`.
pub(super) type Asked = Arc<Mutex<Vec<String>>>;

pub(super) struct Deck(pub(super) Asked);

impl Deck {
    fn note(&self, what: String) {
        locked(&self.0).push(what);
    }
}

impl Player for Deck {
    fn load(&self, id: &str, _: Duration, _: bool) -> Result<()> {
        self.note(format!("load {id}"));
        Ok(())
    }
    fn load_paused_at(&self, id: &str, _: Duration) -> Result<()> {
        self.note(format!("hold {id}"));
        Ok(())
    }
    fn preload(&self, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
    fn play(&self) {
        self.note("play".to_owned());
    }
    fn pause(&self) {
        self.note("pause".to_owned());
    }
    fn seek(&self, at: Duration) {
        self.note(format!("seek {}", at.as_millis()));
    }
    fn set_gain(&self, _: f32) {}
}

/// How many pins it takes, as few as Spotify does.
const PINS: usize = 4;
/// When the first of the Liked Songs was liked.
const LIKED_LAST: i64 = 1_790_000_000;
const NOTHING: &str = "the made-up Spotify has nothing of this";
const ARTISTS: [&str; 6] = [
    "Paper Lanterns",
    "The Night Buses",
    "Olga Winter",
    "Kilometre Zero",
    "Sofa Republic",
    "A Band With a Name That Goes On for Rather Longer Than a Card Is Wide",
];
const TITLES: [&str; 12] = [
    "Morning Static",
    "Left at the Lights",
    "Paper Boats",
    "Eleven Floors Down",
    "Salt",
    "The Long Way Back From the Supermarket on a Sunday Afternoon in the Rain",
    "Harbour",
    "Two Coins",
    "Slow Applause",
    "Tram Number Nine",
    "Écoute",
    "Ștrengar",
];

/// The library, as it stands after what the tests did to it. `mix` is a playlist of the songs a to d.
pub(super) struct Shop {
    playlists: Mutex<Vec<Playlist>>,
    albums: Mutex<Vec<String>>,
    artists: Mutex<Vec<String>>,
    pins: Mutex<Vec<String>>,
    /// How long its own list of the library is under way, with what it says as of when it was asked.
    pub(super) delay: Mutex<Duration>,
    /// The Liked Songs, with when they were liked.
    liked: Mutex<Vec<(String, i64)>>,
    /// The songs of the playlists that were changed.
    songs: Mutex<HashMap<String, Vec<String>>>,
    /// Set, most of it cannot be reached. A search for `broken` sets it, one for `mended` ends it.
    down: AtomicBool,
}

impl Default for Shop {
    fn default() -> Self {
        let list = |id: &str, name: &str, owner: &str, count: u32| Playlist {
            id: id.to_owned(),
            name: name.to_owned(),
            owner: owner.to_owned(),
            owner_id: owner.to_lowercase(),
            owned: owner == "Me",
            cover: Some(cover(id)),
            track_count: count,
            ..Playlist::default()
        };
        Self {
            playlists: Mutex::new(vec![
                list("mix", "Mix", "Me", 4),
                list("long", "Everything, Always", "Me", 235),
                list("rain", "Rainy Days", "Olga", 60),
                list("gym", "Gym", "Me", 30),
                list("zebra", "zebra crossings", "Spotify", 50),
                list("april", "April 2026", "Me", 12),
            ]),
            albums: Mutex::new(vec!["al0".to_owned(), "al7".to_owned(), "al14".to_owned()]),
            artists: Mutex::new(vec!["ar1".to_owned(), "ar3".to_owned()]),
            pins: Mutex::default(),
            delay: Mutex::default(),
            liked: Mutex::new(
                (0..320)
                    .map(|n| (format!("s{}", n * 7), LIKED_LAST - n as i64 * 86_400))
                    .collect(),
            ),
            songs: Mutex::default(),
            down: AtomicBool::new(false),
        }
    }
}

fn cover(seed: &str) -> String {
    format!("/made-up/{seed}.svg")
}

/// The picture at `/made-up/<seed>.svg`: two tones that differ from seed to seed.
pub(super) fn picture(seed: &str) -> String {
    let hue = seed
        .bytes()
        .fold(7_u32, |hue, byte| (hue * 31 + u32::from(byte)) % 360);
    let other = (hue + 70) % 360;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300"><rect width="300" height="300" fill="hsl({hue},62%,42%)"/><circle cx="205" cy="190" r="120" fill="hsl({other},70%,58%)"/></svg>"##
    )
}

pub(super) fn song(id: &str) -> Track {
    Track {
        id: Some(id.to_owned()),
        name: format!("Song {id}"),
        playable: true,
        duration: Duration::from_secs(200),
        ..Track::default()
    }
}

/// A song for each letter.
pub(super) fn songs(letters: &str) -> Vec<Track> {
    letters.chars().map(|c| song(&c.to_string())).collect()
}

/// The song `id` stands for: `s<n>` is `made(n)`, anything else is `song`.
fn known(id: &str) -> Track {
    number(id, "s").map_or_else(|_| song(id), made)
}

/// The `n`th song of the made-up catalogue, `s<n>`: on the album `n / 10`, whose artist is `n / 10 % 6`.
fn made(n: usize) -> Track {
    let album = n / 10;
    Track {
        name: TITLES[n % TITLES.len()].to_owned(),
        artists: ARTISTS[album % ARTISTS.len()].to_owned(),
        artist_refs: vec![artist_ref(album % ARTISTS.len())],
        album: release(album).name,
        album_id: Some(format!("al{album}")),
        cover: Some(cover(&format!("al{album}"))),
        duration: Duration::from_secs(150 + (n as u64 * 37) % 160),
        explicit: n.is_multiple_of(4),
        playcount: Some(1_234_567_890 / (n as u64 % 10 + 1).pow(4)),
        popularity: 90 - (n as u32 % 60),
        ..song(&format!("s{n}"))
    }
}

fn artist_ref(n: usize) -> ArtistRef {
    ArtistRef {
        name: ARTISTS[n].to_owned(),
        id: Some(format!("ar{n}")),
        ..ArtistRef::default()
    }
}

/// The album `al<n>`. Each artist's are six apart: a few albums, an EP, and singles.
fn release(n: usize) -> Album {
    Album {
        id: format!("al{n}"),
        name: format!(
            "{} {}",
            TITLES[(n * 5) % TITLES.len()],
            ["", "II", "III"][n % 3]
        ),
        artists: ARTISTS[n % ARTISTS.len()].to_owned(),
        artist_refs: vec![artist_ref(n % ARTISTS.len())],
        cover: Some(cover(&format!("al{n}"))),
        year: 2025 - n as i32 / 6,
        // the newest of each artist's: today, nine days ago, eighteen...
        release_date: match n {
            0..6 => super::releases::days_ago(n as u64 * 9),
            _ => String::new(),
        },
        track_count: 10,
        release_type: match n / 6 {
            2 => ReleaseType::Ep,
            3..=5 => ReleaseType::Single,
            _ => ReleaseType::Album,
        },
        ..Album::default()
    }
}

fn saved_artist(n: usize) -> SavedArtist {
    SavedArtist {
        id: format!("ar{n}"),
        name: ARTISTS[n].to_owned(),
        cover: Some(cover(&format!("ar{n}"))),
        added_at: None,
    }
}

/// The number in an id such as `al12`.
fn number(id: &str, kind: &str) -> Result<usize> {
    id.strip_prefix(kind)
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| anyhow!(NOTHING))
}

impl Shop {
    async fn change(&self, id: &str, how: impl FnOnce(&mut Vec<String>)) -> Result<()> {
        let mut songs = self.playlist_tracks(id).await?;
        let mut ids = songs.drain(..).filter_map(|song| song.id).collect();
        how(&mut ids);
        locked(&self.songs).insert(id.to_owned(), ids);
        Ok(())
    }

    fn up(&self) -> Result<()> {
        match self.down.load(Ordering::Relaxed) {
            true => Err(anyhow!("error sending request for url: dns error")),
            false => Ok(()),
        }
    }

    fn find(&self, id: &str) -> Result<Playlist> {
        let lists = locked(&self.playlists);
        lists
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| anyhow!(NOTHING))
    }
}

#[async_trait]
impl MusicApi for Shop {
    fn share_url(&self, _: MediaKind, _: &str) -> Option<String> {
        None
    }
    async fn profile(&self) -> Result<UserProfile> {
        Err(anyhow!(NOTHING))
    }
    async fn user(&self, id: &str) -> Result<UserDetail> {
        let mut playlists = locked(&self.playlists).clone();
        playlists.retain(|p| p.owner_id == id);
        let name = playlists
            .first()
            .ok_or_else(|| anyhow!(NOTHING))?
            .owner
            .clone();
        Ok(UserDetail {
            id: id.to_owned(),
            name,
            avatar: None,
            followers: Some(1200),
            following: None,
            playlists,
        })
    }
    async fn artist(&self, _: &str) -> Result<Artist> {
        Err(anyhow!(NOTHING))
    }
    async fn artist_catalogue(&self, id: &str, _: &[Track]) -> Result<ArtistCatalogue> {
        let of = number(id, "ar")?;
        Ok(ArtistCatalogue {
            albums: (0..6).map(|n| release(of + n * 6)).collect(),
            ..ArtistCatalogue::default()
        })
    }
    async fn artist_facts(&self, id: &str) -> Result<ArtistFacts> {
        let of = number(id, "ar")?;
        let others = (0..ARTISTS.len()).filter(|n| *n != of);
        Ok(ArtistFacts {
            similar: others.clone().map(saved_artist).collect(),
            appears_on: others.map(release).collect(),
            monthly_listeners: Some(6_234_000),
            biography: Some("Made up, like everyone here. ".repeat(30)),
            ..ArtistFacts::default()
        })
    }
    async fn artist_tracks(&self, id: &str) -> Result<Vec<Track>> {
        self.up()?;
        let of = number(id, "ar")?;
        Ok((0..60)
            .map(|n| made((of + n / 10 * 6) * 10 + n % 10))
            .collect())
    }
    async fn artist_profile(&self, _: &str) -> Result<ArtistProfile> {
        Err(anyhow!(NOTHING))
    }
    async fn artist_images(&self, ids: Vec<String>) -> Result<HashMap<String, String>> {
        Ok(ids.into_iter().map(|id| (id.clone(), cover(&id))).collect())
    }
    async fn saved_tracks(&self) -> Result<Vec<Track>> {
        let liked = locked(&self.liked).clone();
        let track = |(id, at): (String, i64)| {
            let mut track = known(&id);
            track.added_at = Some(at);
            track
        };
        Ok(liked.into_iter().map(track).collect())
    }
    async fn set_track_saved(&self, id: &str, saved: bool) -> Result<()> {
        locked(&self.liked).retain(|(song, _)| song != id);
        match saved {
            true => self.restore_saved_track(id, LIKED_LAST + 3_600).await,
            false => Ok(()),
        }
    }
    async fn restore_saved_track(&self, id: &str, at: i64) -> Result<()> {
        locked(&self.liked).push((id.to_owned(), at));
        Ok(())
    }
    async fn track(&self, id: &str) -> Result<Track> {
        Ok(known(id))
    }
    async fn track_playcount(&self, _: &str) -> Result<Option<u64>> {
        Ok(None)
    }
    async fn playlists(&self) -> Result<Vec<Playlist>> {
        Ok(locked(&self.playlists).clone())
    }
    /// Everything there is, as Spotify answers it: the pinned first, then the latest played first.
    async fn pin_targets(&self) -> Result<Option<Vec<PinTarget>>> {
        let pins = locked(&self.pins).clone();
        let target = |uri: String, kind, name: String| PinTarget {
            pinned: pins.contains(&uri),
            uri,
            name,
            subtitle: String::new(),
            cover: None,
            kind,
        };
        let lists = locked(&self.playlists).clone();
        let mut all: Vec<PinTarget> = lists
            .into_iter()
            .rev()
            .map(|p| {
                target(
                    format!("spotify:playlist:{}", p.id),
                    PinTargetKind::Playlist,
                    p.name,
                )
            })
            .collect();
        for id in locked(&self.albums).iter().rev() {
            all.push(target(
                format!("spotify:album:{id}"),
                PinTargetKind::Album,
                id.clone(),
            ));
        }
        for id in locked(&self.artists).iter().rev() {
            all.push(target(
                format!("spotify:artist:{id}"),
                PinTargetKind::Artist,
                id.clone(),
            ));
        }
        all.sort_by_key(|t| !t.pinned);
        let delay = *locked(&self.delay);
        tokio::time::sleep(delay).await;
        Ok(Some(all))
    }
    async fn set_pinned(&self, uri: &str, pinned: bool) -> Result<PinOutcome> {
        let mut pins = locked(&self.pins);
        pins.retain(|pin| pin != uri);
        if !pinned {
            return Ok(PinOutcome::Updated);
        }
        if pins.len() >= PINS {
            return Ok(PinOutcome::LimitReached);
        }
        pins.push(uri.to_owned());
        Ok(PinOutcome::Updated)
    }
    async fn create_playlist(&self, name: &str) -> Result<String> {
        let mut lists = locked(&self.playlists);
        let id = format!("new{}", lists.len());
        let made = Playlist {
            id: id.clone(),
            name: name.to_owned(),
            owner: "Me".to_owned(),
            owner_id: "me".to_owned(),
            owned: true,
            ..Playlist::default()
        };
        lists.insert(0, made);
        Ok(id)
    }
    async fn rename_playlist(&self, id: &str, name: &str) -> Result<()> {
        let mut lists = locked(&self.playlists);
        let list = lists.iter_mut().find(|p| p.id == id);
        list.ok_or_else(|| anyhow!(NOTHING))?.name = name.to_owned();
        Ok(())
    }
    async fn delete_playlist(&self, _: &str) -> Result<()> {
        Err(anyhow!(NOTHING))
    }
    async fn remove_playlist_from_library(&self, id: &str) -> Result<()> {
        locked(&self.playlists).retain(|p| p.id != id);
        Ok(())
    }
    async fn add_playlist_to_library(&self, id: &str) -> Result<()> {
        let list = self.playlist(id).await?.playlist;
        locked(&self.playlists).insert(0, list);
        Ok(())
    }
    async fn set_playlist_public(&self, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
    async fn add_track_to_playlist(&self, id: &str, track: &str) -> Result<()> {
        self.change(id, |songs| songs.push(track.to_owned())).await
    }
    async fn remove_track_from_playlist(&self, id: &str, track: &str) -> Result<()> {
        self.change(id, |songs| {
            if let Some(at) = songs.iter().position(|song| song == track) {
                songs.remove(at);
            }
        })
        .await
    }
    async fn reorder_playlist(&self, id: &str, seen: &[String], wanted: &[String]) -> Result<()> {
        self.change(id, |songs| {
            assert_eq!(songs, seen);
            *songs = wanted.to_vec();
        })
        .await
    }
    async fn saved_albums(&self) -> Result<Vec<Album>> {
        self.up()?;
        let saved = locked(&self.albums).clone();
        let album = |(at, id): (usize, &String)| {
            let mut album = release(number(id, "al")?);
            album.added_at = Some(at as i64);
            Ok(album)
        };
        saved.iter().enumerate().map(album).collect()
    }
    async fn set_album_saved(&self, id: &str, saved: bool) -> Result<()> {
        let mut albums = locked(&self.albums);
        albums.retain(|album| album != id);
        if saved {
            albums.push(id.to_owned());
        }
        Ok(())
    }
    async fn saved_artists(&self) -> Result<Vec<SavedArtist>> {
        let followed = locked(&self.artists).clone();
        followed
            .iter()
            .map(|id| Ok(saved_artist(number(id, "ar")?)))
            .collect()
    }
    async fn set_artist_saved(&self, id: &str, saved: bool) -> Result<()> {
        let mut artists = locked(&self.artists);
        artists.retain(|artist| artist != id);
        if saved {
            artists.push(id.to_owned());
        }
        Ok(())
    }
    async fn album(&self, id: &str) -> Result<AlbumDetail> {
        Ok(AlbumDetail {
            album: release(number(id, "al")?),
            tracks: self.album_tracks(id).await?,
        })
    }
    async fn album_tracks(&self, id: &str) -> Result<Vec<Track>> {
        let album = number(id, "al")?;
        Ok((0..10).map(|n| made(album * 10 + n)).collect())
    }
    async fn album_catalogue(&self, id: &str, artist: Option<&str>) -> Result<AlbumCatalogue> {
        let of = number(artist.unwrap_or_default(), "ar")?;
        let mut related: Vec<Album> = (0..6).map(|n| release(of + n * 6)).collect();
        related.retain(|album| album.id != id);
        related.push(release((of + 1) % 6)); // a similar artist's
        Ok(AlbumCatalogue {
            also_like: related,
            ..AlbumCatalogue::default()
        })
    }
    /// Those of the library, and `found<n>`, which only the search knows.
    async fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        let playlist = match self.find(id) {
            Ok(list) => list,
            Err(_) => found_list(number(id, "found")?),
        };
        Ok(PlaylistDetail {
            playlist,
            tracks: self.playlist_tracks(id).await?,
            continuation: None,
        })
    }
    async fn playlist_tracks(&self, id: &str) -> Result<Vec<Track>> {
        self.up()?;
        if let Some(songs) = locked(&self.songs).get(id) {
            return Ok(songs.iter().map(|id| known(id)).collect());
        }
        if id == "mix" {
            return Ok(songs("abcd"));
        }
        let count = match self.find(id) {
            Ok(list) => list.track_count,
            Err(_) => found_list(number(id, "found")?).track_count,
        };
        Ok((0..count as usize).map(|n| made(n * 3)).collect())
    }
    async fn playlist_covers(&self, _: &str, _: usize) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    async fn track_radio(&self, id: &str, _: Option<&str>) -> Result<(Vec<Track>, Option<String>)> {
        let from = number(id, "s")?;
        Ok(((0..25).map(|n| made(from + n * 11)).collect(), None))
    }
    async fn search(&self, query: &str) -> Result<Vec<Track>> {
        match query {
            "broken" => self.down.store(true, Ordering::Relaxed),
            "mended" => self.down.store(false, Ordering::Relaxed),
            _ => {}
        }
        self.up()?;
        match query {
            "nothing" => Ok(Vec::new()),
            _ => Ok((0..20).map(|n| made(n * 13)).collect()),
        }
    }
    async fn search_page(&self, query: &str, page: usize) -> Result<Vec<Track>> {
        let from = page * 20 - 1; // a page can begin with what the last one ended with
        Ok(match query == "nothing" || page > 3 {
            true => Vec::new(),
            false => (from..from + 21).map(|n| made(n * 13)).collect(),
        })
    }
    async fn search_albums_page(&self, _: &str, page: usize) -> Result<Vec<Album>> {
        Ok(match page > 3 {
            true => Vec::new(),
            false => (page * 20..page * 20 + 20).map(release).collect(),
        })
    }
    async fn search_albums(&self, query: &str) -> Result<Vec<Album>> {
        Ok(match query {
            "nothing" => Vec::new(),
            _ => (0..20).map(release).collect(),
        })
    }
    async fn search_playlists(&self, query: &str) -> Result<Vec<Playlist>> {
        Ok(match query {
            "nothing" => Vec::new(),
            _ => (0..20).map(found_list).collect(),
        })
    }
    async fn search_artists(&self, query: &str) -> Result<Vec<SavedArtist>> {
        Ok(match query {
            "nothing" => Vec::new(),
            _ => (0..ARTISTS.len()).map(saved_artist).collect(),
        })
    }
    async fn home(&self) -> Result<HomeFeed> {
        self.up()?;
        let row = |title: &str, items: Vec<GenreItem>| GenreSection {
            title: title.to_owned(),
            items,
        };
        let lists = |from: usize| -> Vec<GenreItem> {
            (from..from + 9)
                .map(|n| GenreItem::Playlist(found_list(n)))
                .collect()
        };
        let mixed = vec![
            GenreItem::Artist(saved_artist(1)),
            GenreItem::Album(release(3)),
            GenreItem::Track(made(42)),
            GenreItem::Artist(saved_artist(5)),
            GenreItem::Album(release(5)),
        ];
        let mut sections = vec![row("Made for you", lists(0)), row("Jump back in", mixed)];
        for n in 2..12 {
            sections.push(row(&format!("Row {n}"), lists(n * 9)));
        }
        Ok(HomeFeed {
            sections,
            ..HomeFeed::default()
        })
    }
    async fn genres(&self) -> Result<Vec<Genre>> {
        let genre = |n: usize| Genre {
            id: format!("g{n}"),
            name: TITLES[n].to_owned(),
            cover: Some(cover(&format!("g{n}"))),
        };
        Ok((0..TITLES.len()).map(genre).collect())
    }
    async fn genre(&self, id: &str) -> Result<GenreDetail> {
        self.up()?;
        let albums = (0..9).map(|n| GenreItem::Album(release(n))).collect();
        Ok(GenreDetail {
            name: TITLES[number(id, "g")?].to_owned(),
            sections: vec![GenreSection {
                title: "New".to_owned(),
                items: albums,
            }],
        })
    }
}

/// A playlist somebody else made, `found<n>`.
fn found_list(n: usize) -> Playlist {
    Playlist {
        id: format!("found{n}"),
        name: format!("{} Mix", TITLES[n % TITLES.len()]),
        owner: ["Olga", "Spotify"][n % 2].to_owned(),
        owner_id: ["olga", "spotify"][n % 2].to_owned(),
        cover: Some(cover(&format!("found{n}"))),
        track_count: 40,
        ..Playlist::default()
    }
}
