//! The first start: nobody is signed in yet, so there is nothing to serve. sonorad then answers only
//! what the wizard in the UI needs, and lists the TV in Spotify's apps on the same network until one
//! of them picks it, which hands over the account. `serve::run` takes over with that session.
//!
//! GET  /api/state   409, which tells the UI to show the wizard instead of Home
//! GET  /api/setup   what the wizard shows: {"stage", "device", "trouble"}
//! POST /api/ui, /api/perf   as in serve.rs

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use music::{ProviderSession, SignInFailure, SignInProblem};
use serde::Serialize;
use spotify::SpotifyProvider;
use tokio::sync::oneshot;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

use crate::serve::{self, UiQuery};

/// How often it is looked at whether the app is still there.
const LOOK: Duration = Duration::from_secs(2);
/// How long the wizard may go without asking before the app is taken for gone: at the start, while
/// the page still comes up, and after.
const FIRST_ASK: Duration = Duration::from_secs(60);
const SILENT: Duration = Duration::from_secs(20);
/// How long the wizard gets to see that the sign-in went through, asking once a second.
const TOLD: Duration = Duration::from_millis(1500);
/// How long the wizard's connections get to close before `serve::run` listens on the same port.
const HANG_UP: Duration = Duration::from_secs(3);
/// How long to wait before the TV is listed again after a sign-in that failed.
const AGAIN: Duration = Duration::from_secs(3);

/// Where the sign-in stands.
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Stage {
    /// Listed in Spotify's apps, for somebody to pick it.
    Waiting,
    /// Picked: Spotify is asked whether the account may come in.
    SigningIn,
    Done,
}

struct Setup {
    device: String,
    now: Mutex<Now>,
}

struct Now {
    stage: Stage,
    /// Why the last try did not work, in words for the listener.
    trouble: Option<String>,
    /// When the wizard last asked.
    asked: Option<Instant>,
    /// Since when the app says it is off the screen.
    hidden: Option<Instant>,
}

#[derive(Serialize)]
struct SetupDto {
    stage: Stage,
    device: String,
    trouble: Option<String>,
}

/// Serves the wizard until an account is signed in, and answers its session. `trouble`: why the
/// account kept from before is no good any more, when there was one. Ends sonorad once the app is
/// gone.
pub async fn run(provider: &SpotifyProvider, trouble: Option<String>) -> Result<ProviderSession> {
    let setup = Arc::new(Setup {
        device: serve::device_name(),
        now: Mutex::new(Now {
            stage: Stage::Waiting,
            trouble,
            asked: None,
            hidden: None,
        }),
    });
    let router = Router::new()
        .route("/api/state", get(async || StatusCode::CONFLICT))
        .route("/api/setup", get(standing))
        .route("/api/ui", post(ui_seen))
        .route("/api/perf", post(perf_report))
        .fallback_service(ServeDir::new(serve::ui_folder()))
        .layer(CorsLayer::permissive())
        .layer(axum::middleware::from_fn_with_state(
            crate::guard::Token::load(),
            crate::guard::guard,
        ))
        .with_state(setup.clone());
    let listener = tokio::net::TcpListener::bind(serve::bind_address()).await?;
    log::info!("setup: nobody is signed in, showing the wizard");
    let (hang_up, hung_up) = oneshot::channel::<()>();
    // without the graceful end, the page's kept-alive connection would go on asking this router
    let mut serving = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(async {
            hung_up.await.ok();
        })
        .await
    });
    let watching = tokio::spawn(stay_with_app(setup.clone()));

    let session = loop {
        match sign_in(provider, &setup).await {
            Ok(session) => break session,
            Err(error) => {
                log::warn!("setup: the sign-in did not work: {error:#}");
                setup.stand(Stage::Waiting, Some(words(&error)));
                tokio::time::sleep(AGAIN).await;
            }
        }
    };
    log::info!("setup: signed in");
    setup.stand(Stage::Done, None);
    watching.abort();
    tokio::time::sleep(TOLD).await;
    hang_up.send(()).ok();
    if tokio::time::timeout(HANG_UP, &mut serving).await.is_err() {
        serving.abort();
    }
    Ok(session)
}

/// One try: listed until picked, then in with the account that brought.
async fn sign_in(provider: &SpotifyProvider, setup: &Setup) -> Result<ProviderSession> {
    let picked = provider.await_pick(&setup.device).await?;
    log::info!("setup: picked in one of Spotify's apps, signing in");
    setup.stand(Stage::SigningIn, None);
    provider.sign_in_picked(picked).await
}

impl Setup {
    fn now(&self) -> std::sync::MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stand(&self, stage: Stage, trouble: Option<String>) {
        let mut now = self.now();
        now.stage = stage;
        now.trouble = trouble;
    }
}

/// Why a kept or a new sign-in did not work, for the listener to read.
pub fn words(error: &anyhow::Error) -> String {
    let said = match error.downcast_ref::<SignInFailure>() {
        Some(SignInFailure(SignInProblem::Premium)) => {
            "This account has no Spotify Premium, which Mareea needs"
        }
        Some(SignInFailure(SignInProblem::Region)) => {
            "Spotify says this account is out of its home country"
        }
        Some(SignInFailure(SignInProblem::Credentials)) => {
            "Spotify no longer accepts this sign-in. Pick the TV again"
        }
        Some(SignInFailure(SignInProblem::Network)) => {
            "Spotify cannot be reached. Is the TV online?"
        }
        _ => "Spotify did not let this account in. Pick the TV again",
    };
    said.to_owned()
}

/// Whether the account kept from before has to be signed in anew, rather than tried again.
pub fn needed(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<SignInFailure>(),
        Some(SignInFailure(
            SignInProblem::Credentials | SignInProblem::Premium
        ))
    )
}

async fn standing(State(setup): State<Arc<Setup>>) -> Json<SetupDto> {
    let mut now = setup.now();
    now.asked = Some(Instant::now());
    Json(SetupDto {
        stage: now.stage,
        device: setup.device.clone(),
        trouble: now.trouble.clone(),
    })
}

async fn ui_seen(State(setup): State<Arc<Setup>>, Query(query): Query<UiQuery>) -> StatusCode {
    setup.now().hidden = (!query.shown).then(Instant::now);
    StatusCode::NO_CONTENT
}

async fn perf_report(body: String) -> StatusCode {
    log::info!("perf: {}", body.trim());
    StatusCode::NO_CONTENT
}

/// Ends sonorad once the app has left the screen or its page has gone quiet, as `App::quit` does
/// with nothing to stop. The screen saver over it is no leave. Away from a TV it never ends.
async fn stay_with_app(setup: Arc<Setup>) {
    let born = Instant::now();
    while crate::luna::available() {
        tokio::time::sleep(LOOK).await;
        let gone = {
            let now = setup.now();
            now.hidden.is_some_and(|since| since.elapsed() >= LOOK)
                || match now.asked {
                    Some(asked) => asked.elapsed() >= SILENT,
                    None => born.elapsed() >= FIRST_ASK,
                }
        };
        if gone && !serve::in_front().await {
            log::info!("setup: the app left the screen, ending");
            serve::close_app().await;
            std::process::exit(0);
        }
    }
}
