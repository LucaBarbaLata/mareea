//! The endpoints the UI's pages read, and those that change the listener's library.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use music::{Album, ArtistFacts, ReleaseType, Track};
use serde::{Deserialize, Serialize};

use super::api::{ApiResult, AppState, told};
use super::dto::{
    AlbumDto, ArtistDto, GenreDto, ItemDto, MeDto, MoreDto, PlaylistDto, SavedDto, SearchDto,
    SectionDto, TrackDto, UserDto, album_dto, dto, playlist, popular_albums,
};
use super::library::Saves;
use super::lists::{list_key, playable};
use super::words::LyricsDto;
use super::{App, Status, locked};

/// The songs at the top of an artist page.
const ARTIST_TOP: usize = 5;
/// The singles beside an artist's albums: some have hundreds.
const ARTIST_SINGLES: usize = 40;
/// How many other releases an album's page shows.
const MORE_BY: usize = 20;
/// Who Spotify says made a compilation of several artists; their other albums are everybody's.
const VARIOUS_ARTISTS: &str = "0LyfQWJT6nXafLPZqxe9Of";
/// How many songs the catalogue is told an artist page already ranks: as many as it ranks itself,
/// so it reads no releases for more.
pub(super) const ARTIST_KNOWN: usize = 30;

pub(super) async fn me(State(app): AppState) -> ApiResult<MeDto> {
    Ok(Json(MeDto {
        id: app.me.id.clone(),
        name: app.me.name.clone(),
    }))
}

/// Spotify's rows, with new releases from the followed artists after the first of them.
pub(super) async fn home(State(app): AppState) -> ApiResult<Vec<SectionDto>> {
    let mut rows = (*app.home().await?).clone();
    if let Some(new) = app.new_releases() {
        rows.insert(rows.len().min(1), new);
    }
    Ok(Json(rows))
}

pub(super) async fn genres(State(app): AppState) -> ApiResult<Arc<Vec<ItemDto>>> {
    Ok(Json(app.genres().await?))
}

pub(super) async fn genre_page(
    State(app): AppState,
    Path(id): Path<String>,
) -> ApiResult<Arc<GenreDto>> {
    Ok(Json(app.genre(&id).await?))
}

pub(super) async fn playlists(State(app): AppState) -> ApiResult<Vec<PlaylistDto>> {
    Ok(Json((*app.library().await?).clone()))
}

pub(super) async fn liked_tracks(State(app): AppState) -> ApiResult<Vec<TrackDto>> {
    Ok(Json(
        app.page_list("liked", "").await?.iter().map(dto).collect(),
    ))
}

#[derive(Deserialize)]
pub(super) struct LyricsParams {
    pub(super) id: Option<String>,
}

pub(super) async fn get_lyrics(
    State(app): AppState,
    Query(params): Query<LyricsParams>,
) -> ApiResult<LyricsDto> {
    let track = {
        let inner = app.lock();
        let remote = inner.remote.as_ref().and_then(|r| r.track.as_ref());
        match params.id {
            Some(id) => inner
                .queue
                .iter()
                .chain(remote)
                .find(|t| t.id.as_deref() == Some(id.as_str()))
                .cloned(),
            None => remote.or_else(|| inner.queue.get(inner.index)).cloned(),
        }
    };
    let Some(track) = track else {
        return Err(told("That song is no longer in the queue").into());
    };
    let sheet = app.lyrics_for(&track).await;
    Ok(Json((*sheet).clone()))
}

pub(super) async fn playlist_tracks(
    State(app): AppState,
    Path(id): Path<String>,
) -> ApiResult<Vec<TrackDto>> {
    let list = app.page_list("playlist", &id).await?;
    Ok(Json(list.iter().map(dto).collect()))
}

pub(super) async fn album_tracks(
    State(app): AppState,
    Path(id): Path<String>,
) -> ApiResult<Vec<TrackDto>> {
    let list = app.page_list("album", &id).await?;
    Ok(Json(list.iter().map(dto).collect()))
}

/// An artist page: the most played songs, then the artist's own albums, the most popular first.
/// The albums rank by the songs `artist_tracks` read, so the catalogue is only asked for the
/// releases: handed as many ranked songs as Spotify ranks itself, it reads no releases for more,
/// and it runs beside the song list instead of after it.
pub(super) async fn artist_page(
    State(app): AppState,
    Path(id): Path<String>,
) -> ApiResult<ArtistDto> {
    let known = vec![Track::default(); ARTIST_KNOWN];
    let (songs, catalogue, facts) = tokio::join!(
        app.fetch_list("artist", &id),
        app.api.artist_catalogue(&id, &known),
        app.api.artist_facts(&id)
    );
    let songs = songs?;
    let facts = facts.unwrap_or_else(|error| {
        log::warn!("serve: no popular releases or biography of artist {id}: {error:#}");
        ArtistFacts::default()
    });
    let releases = match catalogue {
        Ok(catalogue) => catalogue.albums,
        Err(error) => {
            log::warn!("serve: cannot list the albums of artist {id}: {error:#}");
            Vec::new()
        }
    };
    let single = |album: &Album| album.release_type == ReleaseType::Single;
    let mut singles: Vec<AlbumDto> = releases
        .iter()
        .filter(|album| single(album))
        .take(ARTIST_SINGLES)
        .map(album_dto)
        .collect();
    let albums = popular_albums(releases, &facts.popular, &songs);
    let only_singles = albums.first().is_some_and(single);
    let mut albums: Vec<AlbumDto> = albums.iter().map(album_dto).collect();
    if only_singles {
        singles = std::mem::take(&mut albums);
    }
    Ok(Json(ArtistDto {
        top: songs.iter().take(ARTIST_TOP).map(dto).collect(),
        albums,
        singles,
        count: songs.len(),
        listeners: facts.monthly_listeners,
        bio: facts.biography,
        similar: facts.similar,
        appears_on: facts.appears_on.iter().map(album_dto).collect(),
    }))
}

/// More from who made an album, for under its songs: albums and EPs before singles, the newest first.
pub(super) async fn more_by(State(app): AppState, Path(id): Path<String>) -> ApiResult<MoreDto> {
    let album = app.api.album(&id).await?.album;
    let Some((artist, name)) = album
        .artist_refs
        .first()
        .and_then(|artist| Some((artist.id.clone()?, artist.name.clone())))
        .filter(|(artist, _)| artist != VARIOUS_ARTISTS)
    else {
        return Ok(Json(MoreDto::default()));
    };
    let known = vec![Track::default(); ARTIST_KNOWN];
    let mut releases = app.api.artist_catalogue(&artist, &known).await?.albums;
    releases.retain(|other| {
        other.id != id
            && matches!(
                other.release_type,
                ReleaseType::Album | ReleaseType::Ep | ReleaseType::Single
            )
    });
    releases.sort_by_key(|other| other.release_type == ReleaseType::Single);
    releases.truncate(MORE_BY);
    Ok(Json(MoreDto {
        artist: name,
        albums: releases.iter().map(album_dto).collect(),
    }))
}

/// A profile with its public playlists. `playlist:<id>` is whoever made that one, for a card that does
/// not know its maker's account.
pub(super) async fn user_page(State(app): AppState, Path(id): Path<String>) -> ApiResult<UserDto> {
    let id = match id.strip_prefix("playlist:") {
        Some(of) => app.api.playlist(of).await?.playlist.owner_id,
        None => id,
    };
    if id.is_empty() {
        return Err(told("Spotify does not say who made it").into());
    }
    let user = app.api.user(&id).await?;
    let mut playlists: Vec<PlaylistDto> = user.playlists.iter().map(playlist).collect();
    for list in playlists.iter_mut().filter(|list| list.owner.is_empty()) {
        list.owner = user.name.clone();
    }
    Ok(Json(UserDto {
        name: user.name,
        cover: user.avatar,
        followers: user.followers,
        playlists,
    }))
}

#[derive(Deserialize)]
pub(super) struct SearchQuery {
    pub(super) q: String,
    /// tracks | albums | playlists | artists: more of only these, from page 1 on.
    pub(super) kind: Option<String>,
    #[serde(default)]
    pub(super) page: usize,
}

pub(super) async fn search(
    State(app): AppState,
    Query(query): Query<SearchQuery>,
) -> ApiResult<SearchDto> {
    let q = query.q.as_str();
    if let Some(kind) = query.kind.as_deref() {
        return Ok(Json(app.search_on(q, kind, query.page).await?));
    }
    let (found, albums, lists, artists) = tokio::join!(
        app.api.search(q),
        app.api.search_albums(q),
        app.api.search_playlists(q),
        app.api.search_artists(q),
    );
    Ok(Json(SearchDto {
        tracks: app
            .keep(list_key("search", q), found?)
            .iter()
            .map(dto)
            .collect(),
        albums: albums.unwrap_or_default(),
        playlists: lists.unwrap_or_default().iter().map(playlist).collect(),
        artists: artists.unwrap_or_default(),
    }))
}

#[derive(Serialize)]
pub(super) struct ArtistRefDto {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) cover: Option<String>,
}

/// What a song's menu needs beyond its row: whether it is liked, and its artists and album to go to.
#[derive(Serialize)]
pub(super) struct TrackInfoDto {
    pub(super) id: String,
    pub(super) liked: bool,
    pub(super) artists: Vec<ArtistRefDto>,
    pub(super) album_id: Option<String>,
    pub(super) album: String,
    pub(super) cover: Option<String>,
}

/// A radio as a list to look at first, kept so `play?kind=radio` plays what was shown.
pub(super) async fn radio_tracks(
    State(app): AppState,
    Path(id): Path<String>,
) -> ApiResult<Vec<TrackDto>> {
    let list = app.list("radio", &id).await?;
    Ok(Json(list.iter().map(dto).collect()))
}

pub(super) async fn track_info(
    State(app): AppState,
    Path(id): Path<String>,
) -> ApiResult<TrackInfoDto> {
    let track = app.find_track(&id).await?;
    let refs: Vec<(String, String)> = track
        .artist_refs
        .iter()
        .filter_map(|a| Some((a.id.clone()?, a.name.clone())))
        .collect();
    let pictures = match refs.is_empty() {
        true => HashMap::new(),
        false => app
            .api
            .artist_images(refs.iter().map(|(id, _)| id.clone()).collect())
            .await
            .unwrap_or_default(),
    };
    Ok(Json(TrackInfoDto {
        liked: locked(&app.saved).contains(&id),
        artists: refs
            .into_iter()
            .map(|(id, name)| ArtistRefDto {
                cover: pictures.get(&id).cloned(),
                id,
                name,
            })
            .collect(),
        album_id: track.album_id.clone(),
        album: track.album.clone(),
        cover: track.cover.clone(),
        id,
    }))
}

#[derive(Deserialize)]
pub(super) struct PlaylistSongQuery {
    pub(super) playlist: String,
    pub(super) id: String,
    /// For adding: it was just taken out, and goes back to its place.
    pub(super) undo: Option<bool>,
}

/// A song into one of the listener's playlists, unless it is there already. The kept list is
/// read again, so a page showing it is drawn again with the song.
pub(super) async fn playlist_add(
    State(app): AppState,
    Query(query): Query<PlaylistSongQuery>,
) -> ApiResult<Status> {
    let name = app.playlist_name(&query.playlist);
    let shown = app.list("playlist", &query.playlist).await?;
    let back = locked(&app.taken).listed.take().filter(|(list, song, _)| {
        query.undo == Some(true) && (list, song) == (&query.playlist, &query.id)
    });
    let there = |t: &Track| t.id.as_deref() == Some(query.id.as_str());
    if back.is_none() && shown.iter().any(there) {
        return Err(told(format!("Already in {name}")).into());
    }
    app.api
        .add_track_to_playlist(&query.playlist, &query.id)
        .await?;
    if let Some((_, _, row)) = back
        && let Err(error) = app.last_to(&query.playlist, &query.id, row).await
    {
        log::warn!("serve: {} stays at the end of {name}: {error:#}", query.id);
    }
    log::info!("serve: added {} to the playlist {name}", query.id);
    app.read_again("playlist", query.playlist, shown);
    app.library_moved(None);
    Ok(Json(app.status()))
}

/// A song out of one of the listener's playlists: the first of it, when it is there more than once.
pub(super) async fn playlist_remove(
    State(app): AppState,
    Query(query): Query<PlaylistSongQuery>,
) -> ApiResult<Status> {
    let shown = app.list("playlist", &query.playlist).await?;
    app.api
        .remove_track_from_playlist(&query.playlist, &query.id)
        .await?;
    locked(&app.taken).listed = shown
        .iter()
        .position(|t| t.id.as_deref() == Some(query.id.as_str()))
        .map(|row| (query.playlist.clone(), query.id.clone(), row));
    log::info!(
        "serve: removed {} from the playlist {}",
        query.id,
        app.playlist_name(&query.playlist)
    );
    app.read_again("playlist", query.playlist, shown);
    app.library_moved(None);
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct PlaylistMoveQuery {
    pub(super) playlist: String,
    pub(super) id: String,
    /// Where it is and where it goes, among the songs the playlist's page lists.
    pub(super) from: usize,
    pub(super) to: usize,
}

/// A song to another place in one of the listener's playlists. Both places count in the list its page
/// was answered; one that is no longer what Spotify has is refused, as the song would land elsewhere.
pub(super) async fn playlist_move(
    State(app): AppState,
    Query(query): Query<PlaylistMoveQuery>,
) -> ApiResult<Status> {
    let shown = app.list("playlist", &query.playlist).await?;
    let mut songs = app.api.playlist_tracks(&query.playlist).await?;
    songs.retain(|track| track.id.is_some());
    let ids = |songs: &[Track]| -> Vec<String> {
        songs.iter().filter_map(|track| track.id.clone()).collect()
    };
    let seen = ids(&songs);
    let same = ids(&playable(songs.clone())) == ids(&shown);
    let there = shown.get(query.from).and_then(|track| track.id.as_ref()) == Some(&query.id);
    if !same || !there || !move_listed(&mut songs, query.from, query.to) {
        app.read_again("playlist", query.playlist, shown);
        return Err(told("This playlist has changed meanwhile, so nothing was moved").into());
    }
    app.api
        .reorder_playlist(&query.playlist, &seen, &ids(&songs))
        .await?;
    log::info!(
        "serve: moved {} from {} to {} in the playlist {}",
        query.id,
        query.from + 1,
        query.to + 1,
        app.playlist_name(&query.playlist)
    );
    let kept = app.keep(list_key("playlist", &query.playlist), songs);
    app.read_again("playlist", query.playlist, kept);
    app.library_moved(None);
    Ok(Json(app.status()))
}

/// Moves a song of `songs` from one place to another, both counted among the playable ones, as a page
/// lists only those: it goes past the unplayable ones in between. False when there is no such place.
pub(super) fn move_listed(songs: &mut Vec<Track>, from: usize, to: usize) -> bool {
    let listed: Vec<usize> = (0..songs.len()).filter(|&at| songs[at].playable).collect();
    let (Some(&from), Some(&to)) = (listed.get(from), listed.get(to)) else {
        return false;
    };
    let song = songs.remove(from);
    songs.insert(to, song);
    true
}

#[derive(Deserialize)]
pub(super) struct PlaylistNewQuery {
    pub(super) name: String,
    /// The song it starts with.
    pub(super) id: String,
}

/// A new playlist of the listener's with one song in it.
pub(super) async fn playlist_new(
    State(app): AppState,
    Query(query): Query<PlaylistNewQuery>,
) -> ApiResult<Status> {
    make_playlist(app, &query.name, &[query.id]).await
}

#[derive(Deserialize)]
pub(super) struct QueueSaveQuery {
    pub(super) name: String,
}

/// A new playlist of the listener's with what the queue lists: the song that plays and what comes
/// after it, each once.
pub(super) async fn queue_save(
    State(app): AppState,
    Query(query): Query<QueueSaveQuery>,
) -> ApiResult<Status> {
    let mut songs: Vec<String> = match app.queue_elsewhere(usize::MAX).await {
        Some((songs, _)) => songs.into_iter().filter_map(|track| track.id).collect(),
        None => {
            let inner = app.lock();
            let from = inner.index.min(inner.queue.len());
            let songs = inner.queue[from..].iter();
            songs.filter_map(|track| track.id.clone()).collect()
        }
    };
    let mut seen = HashSet::new();
    songs.retain(|id| seen.insert(id.clone()));
    if songs.is_empty() {
        return Err(told("There is nothing in the queue").into());
    }
    make_playlist(app, &query.name, &songs).await
}

async fn make_playlist(app: Arc<App>, name: &str, songs: &[String]) -> ApiResult<Status> {
    let name = name.trim();
    if name.is_empty() {
        return Err(told("The playlist needs a name").into());
    }
    let playlist = app.api.create_playlist(name).await?;
    log::info!("serve: made the playlist {name}, for {} songs", songs.len());
    // there already even if no song goes in, so the library is read either way
    let added = app.api.add_tracks_to_playlist(&playlist, songs).await;
    let shown = locked(&app.library).as_ref().map(|(_, list)| list.clone());
    if let Some(shown) = shown {
        let reader = app.clone();
        tokio::spawn(async move { reader.library_again(shown).await });
    }
    if let Err(error) = added {
        log::warn!("serve: not every song went into {name}: {error:#}");
        let what = match songs {
            [_] => "the song",
            _ => "the songs",
        };
        return Err(told(format!("Made {name}, but {what} did not go in")).into());
    }
    Ok(Json(app.status()))
}

/// Someone else's playlist into the library or out of it. The listener's own stay: taking one out is
/// how Spotify deletes it.
pub(super) async fn playlist_save(
    State(app): AppState,
    Query(query): Query<SaveQuery>,
) -> ApiResult<Status> {
    let own = app
        .library()
        .await?
        .iter()
        .any(|p| p.id == query.id && p.own);
    if own {
        return Err(told("This playlist is your own").into());
    }
    match query.saved {
        true => app.api.add_playlist_to_library(&query.id).await?,
        false => {
            app.api.remove_playlist_from_library(&query.id).await?;
            app.library_now(|lists| lists.retain(|p| p.id != query.id));
        }
    }
    log::info!(
        "serve: a playlist {} the library",
        if query.saved { "into" } else { "out of" }
    );
    app.library_moved(None);
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct PinQuery {
    pub(super) kind: String,
    pub(super) id: String,
    pub(super) pinned: bool,
}

/// Pins something of the library to its top, or no longer: the pins Spotify's own apps show.
pub(super) async fn pin(State(app): AppState, Query(query): Query<PinQuery>) -> ApiResult<Status> {
    app.pin(&query.kind, &query.id, query.pinned).await?;
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct RenameQuery {
    pub(super) id: String,
    pub(super) name: String,
}

pub(super) async fn playlist_rename(
    State(app): AppState,
    Query(query): Query<RenameQuery>,
) -> ApiResult<Status> {
    let name = query.name.trim();
    if name.is_empty() {
        return Err(told("The playlist needs a name").into());
    }
    let own = app
        .library()
        .await?
        .iter()
        .any(|p| p.id == query.id && p.own);
    if !own {
        return Err(told("Only your own playlists can be renamed").into());
    }
    app.api.rename_playlist(&query.id, name).await?;
    app.library_now(|lists| {
        for list in lists.iter_mut().filter(|p| p.id == query.id) {
            list.name = name.to_owned();
        }
    });
    log::info!("serve: a playlist is called {name} now");
    app.library_moved(None);
    Ok(Json(app.status()))
}

pub(super) async fn albums(State(app): AppState) -> ApiResult<Arc<Vec<SavedDto>>> {
    Ok(Json(app.saved(Saves::Albums).await?))
}

pub(super) async fn artists(State(app): AppState) -> ApiResult<Arc<Vec<SavedDto>>> {
    Ok(Json(app.saved(Saves::Artists).await?))
}

#[derive(Deserialize)]
pub(super) struct SaveQuery {
    pub(super) id: String,
    pub(super) saved: bool,
}

/// An album into the Library's saved ones or out of them, which are read again after it.
pub(super) async fn album_save(
    State(app): AppState,
    Query(query): Query<SaveQuery>,
) -> ApiResult<Status> {
    app.api.set_album_saved(&query.id, query.saved).await?;
    app.saves_moved(Saves::Albums);
    Ok(Json(app.status()))
}

/// Follows an artist, or no longer.
pub(super) async fn artist_follow(
    State(app): AppState,
    Query(query): Query<SaveQuery>,
) -> ApiResult<Status> {
    app.api.set_artist_saved(&query.id, query.saved).await?;
    app.saves_moved(Saves::Artists);
    Ok(Json(app.status()))
}
