//! Who may use sonorad's API and UI. Mareea's own page brings this run's secret as `?key=`: bin/start.sh
//! makes one for every run and hands it to the page alone, through Homebrew Channel. Anything else needs
//! the token kept in `$HOME/token`: once as `?token=` on any page, which leaves a cookie for a year, or
//! with that `sonorad` cookie. Without them any page open in the TV's browser, or anyone on the Wi-Fi,
//! could run the TV's music. The UI's files are no secret and the TV itself gets them freely.
//! `SONORAD_OPEN=1` turns the check off.

use std::io::Write as _;
use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt as _;
use std::sync::{Arc, LazyLock};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tower_http::cors::{AllowOrigin, CorsLayer};

const COOKIE: &str = "sonorad";

/// The token the network needs, or none when the check is off.
#[derive(Clone)]
pub struct Token(Option<Arc<str>>);

impl Token {
    #[cfg(test)]
    pub fn of(token: &str) -> Self {
        Self(Some(token.into()))
    }

    /// What another device has to bring, or none when the check is off.
    pub fn asked(&self) -> Option<String> {
        self.0.as_deref().map(str::to_owned)
    }

    /// The token in `$HOME/token`, made (readable by its owner alone) the first time.
    pub fn load() -> Self {
        if std::env::var_os("SONORAD_OPEN").is_some() {
            log::warn!("guard: SONORAD_OPEN is set, the network needs no token");
            return Self(None);
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_owned());
        let path = std::path::Path::new(&home).join("token");
        if let Ok(kept) = std::fs::read_to_string(&path)
            && !kept.trim().is_empty()
        {
            return Self(Some(kept.trim().into()));
        }
        let token: String = std::iter::repeat_with(fastrand::alphanumeric)
            .take(24)
            .collect();
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut file| file.write_all(token.as_bytes()));
        match written {
            Ok(()) => log::info!("guard: made a token for the network in {}", path.display()),
            Err(error) => log::warn!(
                "guard: cannot keep the token in {}: {error}",
                path.display()
            ),
        }
        Self(Some(token.into()))
    }
}

/// This run's secret, which only Mareea's own page is told. None outside the TV app, where the token
/// is the only way in.
fn secret() -> Option<&'static str> {
    static SECRET: LazyLock<Option<String>> = LazyLock::new(|| {
        std::env::var("SONORAD_SECRET")
            .ok()
            .filter(|secret| !secret.is_empty())
    });
    SECRET.as_deref()
}

/// What a request may do with what it brought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Open,
    /// Let in by `?token=`: the answer leaves the cookie that spares the next ones.
    WithCookie,
    Refused,
}

/// Decides over one request. `local`: it comes from the TV itself. `cookies`: its cookie headers.
fn entry<'a>(
    token: &str,
    secret: Option<&str>,
    local: bool,
    path: &str,
    query: &str,
    mut cookies: impl Iterator<Item = &'a str>,
) -> Entry {
    let asks = path == "/ws" || path.starts_with("/api/");
    let brings = |name: &str, value: &str| {
        query
            .split('&')
            .any(|pair| pair.split_once('=') == Some((name, value)))
    };
    if local && secret.is_some_and(|secret| brings("key", secret)) {
        return Entry::Open;
    }
    let cookie = |pair: &str| pair.trim().split_once('=') == Some((COOKIE, token));
    if cookies.any(|value| value.split(';').any(cookie)) {
        return Entry::Open;
    }
    match brings("token", token) {
        true => Entry::WithCookie,
        false if local && !asks => Entry::Open,
        false => Entry::Refused,
    }
}

/// Lets through what may come in (`entry`) and answers the rest with 401.
pub async fn guard(
    State(token): State<Token>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let Some(token) = token.0 else {
        return next.run(request).await;
    };
    let cookies = request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok());
    let entry = entry(
        &token,
        secret(),
        peer.ip().is_loopback(),
        request.uri().path(),
        request.uri().query().unwrap_or_default(),
        cookies,
    );
    match entry {
        Entry::Open => next.run(request).await,
        Entry::WithCookie => {
            let mut response = next.run(request).await;
            let set = format!("{COOKIE}={token}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax");
            if let Ok(value) = HeaderValue::from_str(&set) {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
            response
        }
        Entry::Refused => {
            log::info!(
                "guard: refused {} {} without the token",
                peer.ip(),
                request.uri().path()
            );
            (
                StatusCode::UNAUTHORIZED,
                "sonorad: open this page once with ?token=<the token in /media/developer/mareea/token on the TV>",
            )
                .into_response()
        }
    }
}

/// The pages of other origins that may read what sonorad answers: only the app's own, which WebAppMgr
/// opens from its folder (`file://`, an origin browsers call `null`). It still has to bring the secret.
pub fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| {
            matches!(origin.as_bytes(), b"null" | b"file://")
        }))
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([header::CONTENT_TYPE])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: Option<&str> = Some("run");

    fn come(local: bool, path: &str, query: &str, cookie: &str) -> Entry {
        entry(
            "token",
            SECRET,
            local,
            path,
            query,
            [cookie].into_iter().filter(|cookie| !cookie.is_empty()),
        )
    }

    #[test]
    fn the_tv_needs_the_runs_secret() {
        assert_eq!(come(true, "/api/state", "", ""), Entry::Refused);
        assert_eq!(come(true, "/ws", "", ""), Entry::Refused);
        assert_eq!(come(true, "/api/play", "key=wrong", ""), Entry::Refused);
        assert_eq!(come(true, "/api/play", "id=1&key=run", ""), Entry::Open);
        assert_eq!(come(true, "/ws", "key=run", ""), Entry::Open);
        assert_eq!(come(true, "/hi/home.svg", "", ""), Entry::Open);
        // a browser on the machine itself: the page it opens has to leave it the cookie
        assert_eq!(come(true, "/", "token=token", ""), Entry::WithCookie);
    }

    #[test]
    fn the_network_needs_the_token() {
        assert_eq!(come(false, "/", "", ""), Entry::Refused);
        assert_eq!(come(false, "/api/state", "key=run", ""), Entry::Refused);
        assert_eq!(come(false, "/", "token=token", ""), Entry::WithCookie);
        assert_eq!(
            come(false, "/api/state", "", "a=b; sonorad=token"),
            Entry::Open
        );
        assert_eq!(come(false, "/", "", "sonorad=other"), Entry::Refused);
    }

    /// Started by hand there is no secret, and an empty one must not open the door.
    #[test]
    fn no_secret_opens_nothing() {
        let come = |query| entry("token", None, true, "/api/state", query, [].into_iter());
        assert_eq!(come("key="), Entry::Refused);
        assert_eq!(come("key"), Entry::Refused);
        assert_eq!(come("token=token"), Entry::WithCookie);
    }
}
