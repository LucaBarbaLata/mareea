//! The endpoints of the Settings page, the lossless add-on, the bench and the socket.

use std::sync::Arc;

use axum::Json;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use super::api::{ApiResult, AppState, qr_svg, told};
use super::{App, settings_json};
use crate::about::{self, About};
use crate::lossless::{LosslessDto, Stage};
use crate::settings::Settings;
use crate::update::Newer;

/// How many megabytes of Soloist's songs stay when they are cleared: the one that plays, and the next.
const CACHE_LEFT_MB: u64 = 64;

pub(super) async fn settings(State(app): AppState) -> ApiResult<Settings> {
    Ok(Json(app.settings()))
}

pub(super) async fn settings_set(
    State(app): AppState,
    Json(change): Json<serde_json::Value>,
) -> ApiResult<Settings> {
    Ok(Json(app.set_settings(&change)?))
}

/// What the Settings page says of the account and of itself.
#[derive(Serialize)]
pub(super) struct AboutDto {
    pub(super) account: String,
    pub(super) device: String,
    #[serde(flatten)]
    pub(super) about: About,
}

pub(super) async fn read_about(State(app): AppState) -> ApiResult<AboutDto> {
    Ok(Json(AboutDto {
        account: app.me.name.clone(),
        device: app.device_name.clone(),
        about: about::read(app.soloist, app.born.elapsed(), app.token.clone()).await,
    }))
}

#[derive(Serialize)]
pub(super) struct UpdateDto {
    /// The release to update to, when this is not the newest.
    newer: Option<Newer>,
}

/// Looks whether there is a newer Mareea.
pub(super) async fn update() -> ApiResult<UpdateDto> {
    Ok(Json(UpdateDto {
        newer: crate::update::look().await?,
    }))
}

#[derive(Serialize)]
pub(super) struct ClearedDto {
    freed_mb: u64,
}

/// Clears the songs Soloist keeps on the TV, all but what may be playing.
pub(super) async fn cache_clear() -> ApiResult<ClearedDto> {
    let freed = tokio::task::spawn_blocking(|| soloist::clear_cache(CACHE_LEFT_MB)).await?;
    Ok(Json(ClearedDto {
        freed_mb: freed >> 20,
    }))
}

/// Where the lossless add-on stands. Asking runs Soloist once for its version, so off the runtime.
pub(super) async fn lossless_status(State(app): AppState) -> ApiResult<LosslessDto> {
    let (lossless, on) = (app.lossless.clone(), app.soloist);
    Ok(Json(
        tokio::task::spawn_blocking(move || lossless.status(on)).await?,
    ))
}

pub(super) async fn lossless_install(State(app): AppState) -> ApiResult<LosslessDto> {
    let installed = app.clone();
    app.lossless
        .install(move |paired| {
            if !paired {
                return;
            }
            if let Err(error) = soloist::enable(true) {
                log::warn!("lossless: cannot switch Soloist on: {error:#}");
            }
            installed.lossless.stand(Stage::Ready);
            tokio::spawn(installed.restart("lossless is set up"));
        })
        .map_err(as_it_is)?;
    lossless_status(State(app)).await
}

#[derive(Deserialize)]
pub(super) struct KeyBody {
    pub(super) key: String,
}

/// Takes the API key, from the page the TV's QR code opens on a phone, and goes on to the pairing.
pub(super) async fn lossless_key(
    State(app): AppState,
    Json(body): Json<KeyBody>,
) -> ApiResult<LosslessDto> {
    app.lossless.take_key(&body.key).map_err(as_it_is)?;
    app.pair_lossless().map_err(as_it_is)?;
    lossless_status(State(app)).await
}

/// Tries the pairing again with the key given before.
pub(super) async fn lossless_pair(State(app): AppState) -> ApiResult<LosslessDto> {
    app.pair_lossless().map_err(as_it_is)?;
    lossless_status(State(app)).await
}

pub(super) async fn lossless_cancel(State(app): AppState) -> ApiResult<LosslessDto> {
    app.lossless.cancel();
    app.list_in_connect(true);
    lossless_status(State(app)).await
}

/// Removes the add-on, the songs it kept and its pairing. It may be playing, so sonorad starts over
/// and removes it before anything uses it.
pub(super) async fn lossless_remove(State(app): AppState) -> ApiResult<LosslessDto> {
    app.lossless.cancel();
    crate::lossless::ask_removal()?;
    app.lossless.stand(Stage::Removing);
    tokio::spawn(app.clone().restart("lossless is to be removed"));
    lossless_status(State(app)).await
}

/// The add-on's own refusals are written for the listener.
fn as_it_is(error: anyhow::Error) -> anyhow::Error {
    told(error.to_string())
}

/// The page to paste the API key on, as a QR code for a phone on the same network.
pub(super) async fn lossless_qr(State(app): AppState) -> Response {
    page_qr(&app, "/key.html")
}

/// The whole app, as a QR code for a phone on the same network.
pub(super) async fn about_qr(State(app): AppState) -> Response {
    page_qr(&app, "/")
}

/// A page of sonorad's for another device, its token with it so nobody types one.
fn page_qr(app: &App, page: &str) -> Response {
    let token = app
        .token
        .as_ref()
        .map(|token| format!("?token={token}"))
        .unwrap_or_default();
    let code = about::address().and_then(|address| qr_svg(&format!("{address}{page}{token}")));
    match code {
        Some(code) => ([(header::CONTENT_TYPE, "image/svg+xml")], code).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
pub struct UiQuery {
    pub shown: bool,
}

/// The TV app says it came on screen or left it (see `App::ui_seen`).
pub(super) async fn ui_seen(State(app): AppState, Query(query): Query<UiQuery>) -> StatusCode {
    app.ui_seen(query.shown);
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
pub(super) struct PerfQuery {
    /// Forces the UI's TV mode on or off for the bench, to compare both on the same screen.
    pub(super) tv: Option<bool>,
    /// Runs only the page-switch bench: one page opened with each suspect cost turned off in turn.
    pages: Option<bool>,
    /// Runs only the bench of a sheet on the right, on glass and on a plain ground.
    pub(super) sheets: Option<bool>,
}

/// Asks every open UI to run its bench; the results come back through `perf_report`.
pub(super) async fn perf_run(State(app): AppState, Query(query): Query<PerfQuery>) -> StatusCode {
    let message = serde_json::json!({ "perf": { "tv": query.tv, "pages": query.pages, "sheets": query.sheets } });
    let _ = app.tx.send(message.to_string());
    StatusCode::NO_CONTENT
}

pub(super) async fn perf_report(body: String) -> StatusCode {
    let mut line: String = body.chars().take(4000).collect();
    if line.starts_with("bench") {
        line.push_str(&format!(" | WebAppMgr RSS {}", web_app_memory()));
    }
    log::info!("perf: {line}");
    StatusCode::NO_CONTENT
}

/// The resident memory of the TV's web app processes (WebAppMgr hosts every web app and its
/// renderers), largest first, in MB, and their sum.
fn web_app_memory() -> String {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return "unknown".to_owned();
    };
    let mut sizes: Vec<u64> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("status")).ok())
        .filter(|status| {
            status
                .lines()
                .any(|l| l.trim_start_matches("Name:").trim() == "WebAppMgr")
        })
        .filter_map(|status| {
            status
                .lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|kb| kb.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        })
        .collect();
    if sizes.is_empty() {
        return "unknown".to_owned();
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let total: u64 = sizes.iter().sum();
    let each: Vec<String> = sizes.iter().map(|kb| (kb / 1024).to_string()).collect();
    format!("{} = {} MB", each.join("+"), total / 1024)
}

pub(super) async fn ws(upgrade: WebSocketUpgrade, State(app): AppState) -> Response {
    upgrade.on_upgrade(move |socket| client(socket, app))
}

pub(super) async fn client(mut socket: WebSocket, app: Arc<App>) {
    let mut updates = app.tx.subscribe();
    let first = serde_json::to_string(&app.status()).unwrap_or_default();
    for news in [settings_json(&app.settings()), first] {
        if socket.send(Message::Text(news.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            update = updates.recv() => match update {
                Ok(json) => {
                    if socket.send(Message::Text(json.into())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(_)) => {}
                _ => break,
            },
        }
    }
}
