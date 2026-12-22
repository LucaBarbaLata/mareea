//! The API: its routes, and the endpoints that play and steer. The transport endpoints steer the device that plays
//! elsewhere while one is shown (`App::steer`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use music::Track;
use music::connect::{
    Collection, Command, QueuedTrack, Repeat as RemoteRepeat, Request, Snapshot, Start,
};
use qrcodegen::{QrCode, QrCodeEcc};
use serde::{Deserialize, Serialize};
use tower_http::services::ServeDir;

use super::dto::{TrackDto, dto};
use super::history::recent_tracks;
use super::lists::list_key;
use super::lists::place_of;
use super::pages::{
    album_save, album_tracks, albums, artist_follow, artist_page, artists, genre_page, genres,
    get_lyrics, home, liked_tracks, me, more_by, pin, playlist_add, playlist_move, playlist_new,
    playlist_remove, playlist_rename, playlist_save, playlist_tracks, playlists, queue_save,
    radio_tracks, search, track_info, user_page,
};
use super::sleep::Sleep;
use super::system::{
    about_qr, cache_clear, lossless_cancel, lossless_install, lossless_key, lossless_pair,
    lossless_qr, lossless_remove, lossless_status, perf_report, perf_run, read_about, settings,
    settings_set, ui_seen, update, ws,
};
use super::{App, Inner, Repeat, Status, locked, slider_volume, ui_folder};

/// The longest sleep timer, in minutes.
const SLEEP_MAX: u64 = 12 * 60;
/// How many of another device's upcoming songs the queue panel lists.
const REMOTE_QUEUE: usize = 40;

/// The API and the UI's files, for those `guard` lets in.
pub(super) fn routes(app: Arc<App>, token: crate::guard::Token) -> Router {
    Router::new()
        .route("/api/me", get(me))
        .route("/api/home", get(home))
        .route("/api/playlists", get(playlists))
        .route("/api/liked", get(liked_tracks))
        .route("/api/recent", get(recent_tracks))
        .route("/api/state", get(state))
        .route("/api/lyrics", get(get_lyrics))
        .route("/api/playlist/{id}", get(playlist_tracks))
        .route("/api/album/{id}", get(album_tracks))
        .route("/api/album/save", post(album_save))
        .route("/api/albums", get(albums))
        .route("/api/artists", get(artists))
        .route("/api/artist/follow", post(artist_follow))
        .route("/api/jam/start", post(jam_start))
        .route("/api/jam/end", post(jam_end))
        .route("/api/jam/qr", get(jam_qr))
        .route("/api/artist/{id}", get(artist_page))
        .route("/api/album/{id}/more", get(more_by))
        .route("/api/user/{id}", get(user_page))
        .route("/api/search", get(search))
        .route("/api/genres", get(genres))
        .route("/api/genre/{id}", get(genre_page))
        .route("/api/play", post(play))
        .route("/api/pause", post(pause))
        .route("/api/resume", post(resume))
        .route("/api/toggle", post(toggle))
        .route("/api/next", post(next))
        .route("/api/prev", post(prev))
        .route("/api/seek", post(seek))
        .route("/api/volume", post(volume))
        .route("/api/shuffle", post(shuffle))
        .route("/api/repeat", post(repeat))
        .route("/api/here", post(here))
        .route("/api/sleep", post(sleep))
        .route("/api/like", post(like))
        .route("/api/queue", get(queue))
        .route("/api/jump", post(jump))
        .route("/api/queue/add", post(queue_add))
        .route("/api/queue/save", post(queue_save))
        .route("/api/track/{id}", get(track_info))
        .route("/api/radio/{id}", get(radio_tracks))
        .route("/api/playlist/add", post(playlist_add))
        .route("/api/playlist/remove", post(playlist_remove))
        .route("/api/playlist/move", post(playlist_move))
        .route("/api/playlist/new", post(playlist_new))
        .route("/api/playlist/save", post(playlist_save))
        .route("/api/playlist/rename", post(playlist_rename))
        .route("/api/pin", post(pin))
        .route("/api/debug/control", post(debug_control))
        .route("/api/perf/run", post(perf_run))
        .route("/api/perf", post(perf_report))
        .route("/api/ui", post(ui_seen))
        .route("/api/settings", get(settings).post(settings_set))
        .route("/api/about", get(read_about))
        .route("/api/update", get(update))
        .route("/api/cache/clear", post(cache_clear))
        .route("/api/lossless", get(lossless_status))
        .route("/api/lossless/install", post(lossless_install))
        .route("/api/lossless/key", post(lossless_key))
        .route("/api/lossless/pair", post(lossless_pair))
        .route("/api/lossless/cancel", post(lossless_cancel))
        .route("/api/lossless/remove", post(lossless_remove))
        .route("/api/lossless/qr", get(lossless_qr))
        .route("/api/about/qr", get(about_qr))
        .route("/ws", get(ws))
        .fallback_service(ServeDir::new(ui_folder()))
        .layer(crate::guard::cors())
        .layer(axum::middleware::from_fn_with_state(
            token,
            crate::guard::guard,
        ))
        .with_state(app)
}

/// An error whose text is meant for the listener. The UI shows any other one as `plain` puts it.
#[derive(Debug)]
struct Told(String);

impl std::fmt::Display for Told {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Told {}

/// An error that says to the listener, as it is, why something did not happen.
pub(super) fn told(text: impl Into<String>) -> anyhow::Error {
    Told(text.into()).into()
}

pub(super) struct ApiError(anyhow::Error);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let text = match self.0.downcast_ref::<Told>() {
            Some(told) => told.0.clone(),
            None => {
                log::warn!("serve: {:#}", self.0);
                plain(&format!("{:#}", self.0)).to_owned()
            }
        };
        (StatusCode::INTERNAL_SERVER_ERROR, text).into_response()
    }
}

/// What an error means to somebody on a couch: whether to look at the network, to wait or just to try
/// again. The log has what it was.
pub(super) fn plain(error: &str) -> &'static str {
    let error = error.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| error.contains(word));
    if says(&[
        "429",
        "too many requests",
        "rate limit",
        "resource exhausted",
    ]) {
        "Spotify asks for a short break. Try again in a minute."
    } else if says(&[
        "dns",
        "lookup",
        "connection",
        "to connect",
        "timed out",
        "timeout",
        "deadline",
        "unreachable",
        "network",
        "broken pipe",
        "reset by peer",
        "error sending request",
    ]) {
        "There is no connection right now. Is the TV online?"
    } else {
        "Something went wrong on the way."
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

pub(super) type ApiResult<T> = Result<Json<T>, ApiError>;

pub(super) type AppState = State<Arc<App>>;

pub(super) async fn state(State(app): AppState) -> ApiResult<Status> {
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct PlayQuery {
    pub(super) kind: String,
    pub(super) id: Option<String>,
    pub(super) q: Option<String>,
    pub(super) index: Option<usize>,
    /// The song at `index` in the list the UI shows, which may be another one than is kept here.
    pub(super) track: Option<String>,
    /// Plays with shuffle on or off from here on; left out, shuffle stays as it is.
    pub(super) shuffle: Option<bool>,
}

pub(super) async fn play(
    State(app): AppState,
    Query(query): Query<PlayQuery>,
) -> ApiResult<Status> {
    let id = query.id.unwrap_or_default();
    let context = match query.kind.as_str() {
        "playlist" => Some(Collection::Playlist(id.clone())),
        "album" => Some(Collection::Album(id.clone())),
        "liked" => Some(Collection::Saved),
        _ => None,
    };
    let id = match query.kind.as_str() {
        "search" => query.q.unwrap_or_default(),
        _ => id,
    };
    let list = app.list(&query.kind, &id).await?;
    let context = match query.kind.as_str() {
        "radio" => locked(&app.radios)
            .get(&id)
            .cloned()
            .map(Collection::Playlist),
        _ => context,
    };
    let index = query.index.unwrap_or(0);
    let (list, index, context) = match query.track {
        None => (list.to_vec(), index, context),
        Some(track) => match place_of(&list, index, &track) {
            Some(at) => (list.to_vec(), at, context),
            // gone from the list since the UI read it: the song picked still plays, on its own
            None => (vec![app.find_track(&track).await?], 0, None),
        },
    };
    *locked(&app.started_at) = Some(Instant::now());
    app.start(list, index, context, None, query.shuffle)?;
    Ok(Json(app.status()))
}

pub(super) async fn pause(State(app): AppState) -> ApiResult<Status> {
    if !app.steer(Command::Pause) {
        app.halt();
    }
    Ok(Json(app.status()))
}

pub(super) async fn resume(State(app): AppState) -> ApiResult<Status> {
    if !app.steer(Command::Play) {
        app.resume()?;
    }
    Ok(Json(app.status()))
}

async fn toggle(State(app): AppState) -> ApiResult<Status> {
    let playing = matches!(app.status().state, "playing" | "loading");
    let command = match playing {
        true => Command::Pause,
        false => Command::Play,
    };
    if !app.steer(command) {
        match playing {
            true => app.halt(),
            false => app.resume()?,
        }
    }
    Ok(Json(app.status()))
}

pub(super) async fn next(State(app): AppState) -> ApiResult<Status> {
    if !app.steer(Command::Next) {
        app.step(true)?;
    }
    Ok(Json(app.status()))
}

async fn prev(State(app): AppState) -> ApiResult<Status> {
    if !app.steer(Command::Previous) {
        app.step(false)?;
    }
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct SeekQuery {
    pub(super) ms: u64,
}

pub(super) async fn seek(
    State(app): AppState,
    Query(query): Query<SeekQuery>,
) -> ApiResult<Status> {
    let to = Duration::from_millis(query.ms);
    if !app.steer(Command::Seek(to)) {
        app.player.seek(to);
    }
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct VolumeQuery {
    v: f32,
}

pub(super) async fn volume(
    State(app): AppState,
    Query(query): Query<VolumeQuery>,
) -> ApiResult<Status> {
    let level = match &app.tv_volume {
        Some(_) => {
            let most = app.settings().slider_max as f32 / 100.0;
            slider_volume(app.lock().status.volume, query.v, most)
        }
        None => query.v,
    };
    Ok(Json(app.set_volume(level)))
}

#[derive(Deserialize)]
pub(super) struct ShuffleQuery {
    pub(super) on: bool,
}

pub(super) async fn shuffle(
    State(app): AppState,
    Query(query): Query<ShuffleQuery>,
) -> ApiResult<Status> {
    if !app.steer(Command::Shuffle(query.on)) {
        app.set_shuffle(query.on);
    }
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct RepeatQuery {
    pub(super) mode: String,
}

pub(super) async fn repeat(
    State(app): AppState,
    Query(query): Query<RepeatQuery>,
) -> ApiResult<Status> {
    let mode = match query.mode.as_str() {
        "off" => Repeat::Off,
        "all" => Repeat::All,
        "one" => Repeat::One,
        other => return Err(anyhow!("unknown repeat mode `{other}`").into()),
    };
    if !app.steer(Command::Repeat(mode.remote())) {
        app.set_repeat(mode);
    }
    Ok(Json(app.status()))
}

/// Starts a Jam on what plays here, or finds the one that runs; its link comes with the status.
async fn jam_start(State(app): AppState) -> ApiResult<Status> {
    let link = app
        .link
        .as_ref()
        .ok_or_else(|| told("Spotify Connect is not running"))?;
    {
        let mut inner = app.lock();
        if inner.remote.is_some() || inner.status.state == "idle" {
            return Err(told("Play something on this TV first").into());
        }
        inner.jam.started = Some(Instant::now());
        show_jam_link(&mut inner);
        app.publish(&inner);
    }
    link.send(Request::Start);
    Ok(Json(app.status()))
}

/// Has the status carry the link of a session that counts as a Jam (`JamSeen`).
pub(super) fn show_jam_link(inner: &mut Inner) {
    let others = inner.status.jam.iter().flatten().any(|member| !member.you);
    let counts = others || inner.jam.started.is_some();
    inner.status.jam_link = inner.jam.link.clone().filter(|_| counts);
}

/// Ends the Jam for everyone as its host, or leaves it.
async fn jam_end(State(app): AppState) -> ApiResult<Status> {
    let link = app
        .link
        .as_ref()
        .ok_or_else(|| told("Spotify Connect is not running"))?;
    link.send(Request::Leave);
    {
        let mut inner = app.lock();
        inner.jam.started = None;
        inner.status.jam = None;
        show_jam_link(&mut inner);
        app.publish(&inner);
    }
    Ok(Json(app.status()))
}

/// The code a phone's camera reads the Jam's link from.
async fn jam_qr(State(app): AppState) -> Response {
    let Some(code) = app.status().jam_link.and_then(|link| qr_svg(&link)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    ([(header::CONTENT_TYPE, "image/svg+xml")], code).into_response()
}

/// `text` as a QR code in black on white, with the quiet edge readers want around it.
pub(super) fn qr_svg(text: &str) -> Option<String> {
    const EDGE: i32 = 3;
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let mut dark = String::new();
    for y in 0..code.size() {
        for x in (0..code.size()).filter(|x| code.get_module(*x, y)) {
            dark.push_str(&format!("M{},{}h1v1h-1z", x + EDGE, y + EDGE));
        }
    }
    let size = code.size() + 2 * EDGE;
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" shape-rendering="crispEdges"><path fill="#fff" d="M0,0h{size}v{size}H0z"/><path d="{dark}"/></svg>"##
    ))
}

pub(super) async fn here(State(app): AppState) -> ApiResult<Status> {
    app.move_here()?;
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct SleepQuery {
    /// In how many minutes; 0 takes the timer back.
    pub(super) min: Option<u64>,
    /// Once the song that plays ends.
    pub(super) song: Option<bool>,
}

pub(super) async fn sleep(
    State(app): AppState,
    Query(query): Query<SleepQuery>,
) -> ApiResult<Status> {
    let sleep = match (query.song == Some(true), query.min.unwrap_or(0)) {
        (true, _) => {
            let inner = app.lock();
            let plays =
                inner.remote.is_none() && matches!(inner.status.state, "playing" | "loading");
            if !plays {
                return Err(told("Nothing plays on this TV").into());
            }
            Some(Sleep::Song(Duration::from_millis(inner.status.position_ms)))
        }
        (false, 0) => None,
        (false, min) => Some(Sleep::At(
            Instant::now() + Duration::from_secs(min.min(SLEEP_MAX) * 60),
        )),
    };
    app.set_sleep(sleep);
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct LikeQuery {
    pub(super) saved: bool,
    /// The song, else the one playing.
    pub(super) id: Option<String>,
    /// It was just taken out, and goes back as liked when it was.
    undo: Option<bool>,
}

async fn like(State(app): AppState, Query(query): Query<LikeQuery>) -> ApiResult<Status> {
    let id = match query.id {
        Some(id) => id,
        None => app
            .status()
            .track
            .map(|t| t.id)
            .ok_or_else(|| told("Nothing is playing"))?,
    };
    let since = locked(&app.taken)
        .liked
        .take()
        .filter(|(song, _)| *song == id && query.undo == Some(true));
    match since {
        Some((_, since)) if query.saved => app.api.restore_saved_track(&id, since).await?,
        _ => app.api.set_track_saved(&id, query.saved).await?,
    }
    if !query.saved {
        let kept = locked(&app.lists)
            .get(&list_key("liked", ""))
            .and_then(|(_, list)| list.iter().find(|t| t.id.as_deref() == Some(&id))?.added_at);
        locked(&app.taken).liked = kept.map(|since| (id.clone(), since));
    }
    app.forget_liked();
    {
        let mut saved = locked(&app.saved);
        if query.saved {
            saved.insert(id.clone());
        } else {
            saved.remove(&id);
        }
    }
    let mut inner = app.lock();
    let here = inner.status.track.as_ref().map(|t| t.id.as_str()) == Some(id.as_str());
    if here {
        inner.status.liked = query.saved;
    }
    let remote = inner
        .remote
        .as_mut()
        .filter(|r| r.track_id() == Some(id.as_str()));
    let elsewhere = remote.is_some();
    if let Some(remote) = remote {
        remote.liked = query.saved;
    }
    if here || elsewhere {
        app.publish(&inner);
    }
    Ok(Json(app.stamped(&inner)))
}

#[derive(Deserialize)]
pub(super) struct QueueAddQuery {
    pub(super) id: String,
    /// Right after the current track ("Play next") instead of after the songs queued so far.
    pub(super) next: Option<bool>,
}

/// A song into the queue; with nothing queued at all it simply plays. While another device plays,
/// it goes into that device's queue, where a song queued by hand plays next anyway.
async fn queue_add(State(app): AppState, Query(query): Query<QueueAddQuery>) -> ApiResult<Status> {
    let enqueue = Command::Enqueue {
        id: query.id.clone(),
        added_by: None,
    };
    if app.steer(enqueue) {
        return Ok(Json(app.status()));
    }
    let track = app.find_track(&query.id).await?;
    let empty = app.lock().queue.is_empty();
    match empty {
        true => {
            *locked(&app.started_at) = Some(Instant::now());
            app.start(vec![track], 0, None, None, None)?
        }
        false => app.queue_up(track, query.next.unwrap_or(false)),
    }
    Ok(Json(app.status()))
}

#[derive(Deserialize)]
pub(super) struct ControlQuery {
    /// `self`, `soloist` or a device id.
    pub(super) to: String,
    /// start | next | previous | pause | play | shuffle | repeat | queue (never a volume)
    cmd: String,
    /// For start: liked | playlist | album, with `id`, and the song's `index` in that list. For
    /// shuffle: `index` 1 is on. For repeat: off | all | one. For queue: the song's `id`.
    pub(super) kind: Option<String>,
    pub(super) id: Option<String>,
    pub(super) index: Option<usize>,
}

/// Debug: sends a Spotify Connect command from this device to another one (or to itself) the way
/// a phone does, to see what the TV does with a phone's pick, skip or volume without the phone.
async fn debug_control(
    State(app): AppState,
    Query(query): Query<ControlQuery>,
) -> ApiResult<serde_json::Value> {
    let link = app
        .link
        .clone()
        .ok_or_else(|| told("Spotify Connect is not running"))?;
    let device = match query.to.as_str() {
        "self" => link.device().to_owned(),
        "soloist" => locked(&app.roster_devices)
            .iter()
            .find(|d| d.name == app.device_name)
            .map(|d| d.id.clone())
            .ok_or_else(|| told("Spotify does not list this TV right now"))?,
        other => other.to_owned(),
    };
    let command = match query.cmd.as_str() {
        "start" => {
            let kind = query.kind.as_deref().unwrap_or("liked");
            let id = query.id.clone().unwrap_or_default();
            let list = app.list(kind, &id).await?;
            let index = query.index.unwrap_or(0).min(list.len().saturating_sub(1));
            let track = list
                .get(index)
                .and_then(|t| t.id.clone())
                .ok_or_else(|| told("That song is no longer there"))?;
            let context = match kind {
                "liked" => Some(Collection::Saved),
                "playlist" => Some(Collection::Playlist(id)),
                "album" => Some(Collection::Album(id)),
                _ => None,
            };
            Command::Start(Start {
                state: Arc::new(Snapshot {
                    track: Some(QueuedTrack::new(track, false)),
                    context,
                    index: Some(index),
                    playing: true,
                    ..Snapshot::default()
                }),
                preserve_queue: false,
                restart: true,
            })
        }
        "next" => Command::Next,
        "previous" => Command::Previous,
        "pause" => Command::Pause,
        "play" => Command::Play,
        "shuffle" => Command::Shuffle(query.index == Some(1)),
        "repeat" => Command::Repeat(match query.kind.as_deref() {
            Some("all") => RemoteRepeat::All,
            Some("one") => RemoteRepeat::One,
            _ => RemoteRepeat::Off,
        }),
        "queue" => Command::Enqueue {
            id: query.id.clone().unwrap_or_default(),
            added_by: None,
        },
        other => return Err(anyhow!("unknown command `{other}`").into()),
    };
    log::info!("debug: sending {} to {device}", query.cmd);
    link.send(Request::Control(device.clone(), command));
    Ok(Json(serde_json::json!({ "to": device })))
}

#[derive(Serialize)]
pub(super) struct QueueDto {
    /// Queue position of the first track listed, which is the one playing.
    offset: usize,
    pub(super) total: usize,
    /// How long all of it plays from that track's start on, unless not every song of it is known.
    left_ms: Option<u64>,
    pub(super) tracks: Vec<TrackDto>,
}

#[derive(Deserialize)]
pub(super) struct QueueParams {
    limit: Option<usize>,
}

impl App {
    /// What another device plays, while it is shown here: its song, then what it plays next as far as
    /// the songs can be read, `limit` at most; and how many there are.
    pub(super) async fn queue_elsewhere(&self, limit: usize) -> Option<(Vec<Track>, usize)> {
        let (track, upcoming) = {
            let inner = self.lock();
            let remote = inner.remote.as_ref()?;
            (remote.track.clone()?, remote.state.upcoming.clone())
        };
        let ids = upcoming
            .iter()
            .take(limit.min(REMOTE_QUEUE).saturating_sub(1))
            .map(|t| t.id.clone())
            .collect();
        let next = self.resolve(ids).await;
        let tracks = std::iter::once(track).chain(next).collect();
        Some((tracks, upcoming.len() + 1))
    }
}

pub(super) async fn queue(
    State(app): AppState,
    Query(params): Query<QueueParams>,
) -> ApiResult<QueueDto> {
    let limit = params.limit.unwrap_or(100);
    if let Some((tracks, total)) = app.queue_elsewhere(limit).await {
        let tracks: Vec<TrackDto> = tracks.iter().map(dto).collect();
        let left_ms = (tracks.len() == total).then(|| tracks.iter().map(|t| t.duration_ms).sum());
        return Ok(Json(QueueDto {
            offset: 0,
            total,
            left_ms,
            tracks,
        }));
    }
    let inner = app.lock();
    let offset = inner.index.min(inner.queue.len());
    let end = (offset + params.limit.unwrap_or(100)).min(inner.queue.len());
    Ok(Json(QueueDto {
        offset,
        total: inner.queue.len(),
        left_ms: Some(
            inner.queue[offset..]
                .iter()
                .map(|t| t.duration.as_millis() as u64)
                .sum(),
        ),
        tracks: inner.queue[offset..end].iter().map(dto).collect(),
    }))
}

#[derive(Deserialize)]
pub(super) struct JumpQuery {
    pub(super) index: usize,
    /// The song the UI shows at `index`.
    pub(super) track: Option<String>,
}

pub(super) async fn jump(
    State(app): AppState,
    Query(query): Query<JumpQuery>,
) -> ApiResult<Status> {
    if let Some(device) = app.remote_device() {
        return Err(told(format!("Pick songs from the queue on {}", device.name)).into());
    }
    app.jump(query.index, query.track.as_deref())?;
    Ok(Json(app.status()))
}
