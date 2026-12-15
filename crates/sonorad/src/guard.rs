//! Who may use sonorad's API and UI. The TV itself (loopback) always may; anything else on the
//! network only with the token kept in `$HOME/token`: once as `?token=` on any page, which leaves
//! a cookie for a year, or with that `sonorad` cookie. Without it anyone on the Wi-Fi could run
//! the TV's music. `SONORAD_OPEN=1` turns the check off.

use std::io::Write as _;
use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt as _;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

const COOKIE: &str = "sonorad";

/// The token the network needs, or none when the check is off.
#[derive(Clone)]
pub struct Token(Option<Arc<str>>);

impl Token {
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

/// Lets the TV through, and the network with the token; a request bringing `?token=` also gets
/// the cookie that spares the next ones.
pub async fn guard(
    State(token): State<Token>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let Some(token) = token.0 else {
        return next.run(request).await;
    };
    if peer.ip().is_loopback() {
        return next.run(request).await;
    }
    let cookie = format!("{COOKIE}={token}");
    let has_cookie = request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .any(|pair| pair.trim() == cookie);
    if has_cookie {
        return next.run(request).await;
    }
    let asked = format!("token={token}");
    let has_query = request
        .uri()
        .query()
        .is_some_and(|query| query.split('&').any(|pair| pair == asked));
    if !has_query {
        log::info!("guard: refused {} without the token", peer.ip());
        return (
            StatusCode::UNAUTHORIZED,
            "sonorad: open this page once with ?token=<the token in /media/developer/musiclite/token on the TV>",
        )
            .into_response();
    }
    let mut response = next.run(request).await;
    let set = format!("{cookie}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax");
    if let Ok(value) = HeaderValue::from_str(&set) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}
