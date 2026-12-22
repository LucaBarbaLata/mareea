use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use librespot_core::error::ErrorKind;
use librespot_core::{Error, Session};
use music::{Contributor, Playlist, UserDetail, UserProfile, escape};
use serde::Deserialize;
use tokio::task::JoinSet;

use crate::pace::paced;
use crate::wire;

const USER_PREFIX: &str = "spotify:user:";
const PLAYLIST_PREFIX: &str = "spotify:playlist:";
const PLAYLISTS: u32 = 50;
/// How long the name and picture of an account are taken from what was read before.
const FRESH: Duration = Duration::from_secs(6 * 60 * 60);
/// How long names are left alone after Spotify said it was asked for too many profiles, so the
/// profile somebody opens still has a chance.
const BREAK: Duration = Duration::from_secs(60);

/// Who was looked up already. Every read of the library names the owner of each playlist in it, and
/// Spotify soon refuses that many profiles.
static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Known {
    people: HashMap<String, (Instant, Contributor)>,
    refused: Option<Instant>,
}

impl Known {
    /// The accounts among `ids` to ask Spotify for at `now`.
    fn missing(&self, ids: HashSet<String>, now: Instant) -> Vec<String> {
        let within = |at: Instant, time| now.saturating_duration_since(at) < time;
        if self.refused.is_some_and(|at| within(at, BREAK)) {
            return Vec::new();
        }
        let fresh = |id: &String| {
            self.people
                .get(id)
                .is_some_and(|(at, _)| within(*at, FRESH))
        };
        ids.into_iter().filter(|id| !fresh(id)).collect()
    }
}

fn known() -> MutexGuard<'static, Known> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Default, Deserialize)]
struct Profile {
    display_name: Option<String>,
    name: Option<String>,
    image_url: Option<String>,
    followers_count: Option<u64>,
    following_count: Option<u64>,
    #[serde(default)]
    public_playlists: Vec<Listed>,
}

#[derive(Debug, Default, Deserialize)]
struct Listed {
    uri: Option<String>,
    name: Option<String>,
    image_url: Option<String>,
    owner_name: Option<String>,
    owner_uri: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Circle {
    #[serde(default)]
    profiles: Vec<Profile>,
}

impl Profile {
    fn label(&self) -> Option<&str> {
        self.display_name
            .as_deref()
            .or(self.name.as_deref())
            .filter(|label| !label.is_empty())
    }

    fn avatar(&self) -> Option<String> {
        self.image_url
            .as_deref()
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
    }
}

pub fn username(uri: &str) -> String {
    uri.strip_prefix(USER_PREFIX).unwrap_or(uri).to_owned()
}

pub async fn profile(session: &Session, user_id: &str) -> Result<UserDetail> {
    let id = username(user_id);
    let found = fetch(session, &id, PLAYLISTS)
        .await
        .with_context(|| format!("cannot read the profile of {id}"))?;

    let (followers, following) = counts(session, &id, &found).await;
    let playlists = found.public_playlists.iter().filter_map(listed).collect();

    Ok(UserDetail {
        name: found.label().unwrap_or(&id).to_owned(),
        avatar: found.avatar(),
        followers,
        following,
        playlists,
        id,
    })
}

/// The signed-in account, named and pictured from its own profile. Signing in calls this, so a
/// profile Spotify will not hand over falls back to the bare username rather than failing.
pub async fn own(session: &Session) -> UserProfile {
    let id = session.username();
    let found = fetch(session, &id, 0).await.unwrap_or_default();
    UserProfile {
        display_name: found.label().unwrap_or(&id).to_owned(),
        avatar: found.avatar(),
        id,
    }
}

/// The names and pictures of `ids`, without those that neither Spotify nor an earlier look tells.
pub async fn contributors(session: &Session, ids: HashSet<String>) -> HashMap<String, Contributor> {
    let missing = known().missing(ids.clone(), Instant::now());
    let mut pending = JoinSet::new();
    for id in missing {
        let session = session.clone();
        pending.spawn(async move {
            let found = fetch(&session, &id, 0).await;
            (id, found)
        });
    }

    while let Some(joined) = pending.join_next().await {
        let Ok((id, found)) = joined else {
            continue;
        };
        match found {
            Ok(found) => {
                let person = Contributor {
                    name: found.label().unwrap_or(&id).to_owned(),
                    avatar: found.avatar(),
                    id: id.clone(),
                };
                known().people.insert(id, (Instant::now(), person));
            }
            Err(error) => {
                log::debug!("profiles: cannot resolve {id}: {error}");
                if error.kind == ErrorKind::ResourceExhausted {
                    known().refused = Some(Instant::now());
                }
            }
        }
    }

    let known = known();
    ids.into_iter()
        .filter_map(|id| {
            known
                .people
                .get(&id)
                .map(|(_, person)| (id, person.clone()))
        })
        .collect()
}

pub async fn display_names(
    session: &Session,
    usernames: HashSet<String>,
) -> HashMap<String, String> {
    contributors(session, usernames)
        .await
        .into_iter()
        .map(|(id, found)| (id, found.name))
        .collect()
}

async fn counts(session: &Session, username: &str, found: &Profile) -> (Option<u64>, Option<u64>) {
    let followers = async {
        match found.followers_count {
            Some(count) => Some(count),
            None => circle(session, username, true).await,
        }
    };
    let following = async {
        match found.following_count {
            Some(count) => Some(count),
            None => circle(session, username, false).await,
        }
    };

    tokio::join!(followers, following)
}

async fn circle(session: &Session, username: &str, followers: bool) -> Option<u64> {
    let client = session.spclient();
    let body = match followers {
        true => {
            client
                .get_user_followers(&escape::component(username))
                .await
        }
        false => {
            client
                .get_user_following(&escape::component(username))
                .await
        }
    }
    .inspect_err(|error| log::debug!("profiles: cannot count the circle of {username}: {error}"))
    .ok()?;

    let circle = serde_json::from_slice::<Circle>(&body)
        .inspect_err(|error| log::debug!("profiles: cannot decode the circle: {error}"))
        .ok()?;

    Some(circle.profiles.len() as u64)
}

async fn fetch(session: &Session, username: &str, playlists: u32) -> Result<Profile, Error> {
    let name = escape::component(username);
    let body = paced(|| {
        session
            .spclient()
            .get_user_profile(&name, Some(playlists), Some(0))
    })
    .await?;
    Ok(serde_json::from_slice(&body)?)
}

fn listed(found: &Listed) -> Option<Playlist> {
    let id = found
        .uri
        .as_deref()?
        .strip_prefix(PLAYLIST_PREFIX)
        .filter(|id| !id.is_empty())?;
    let name = found.name.as_deref().filter(|name| !name.is_empty())?;

    Some(Playlist {
        id: id.to_owned(),
        name: name.to_owned(),
        owner_id: found.owner_uri.as_deref().map(username).unwrap_or_default(),
        owner: found
            .owner_name
            .clone()
            .or_else(|| found.owner_uri.as_deref().map(username))
            .unwrap_or_default(),
        owned: false,
        collaborative: false,
        blend: false,
        public: true,
        cover: found
            .image_url
            .as_deref()
            .filter(|url| wire::fetchable(url))
            .map(str::to_owned),
        track_count: 0,
        modified_at: None,
        read_only: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_once_for_everybody_and_not_at_all_after_a_refusal() {
        let start = Instant::now();
        let ids = || HashSet::from(["ana".to_owned(), "ion".to_owned()]);
        let person = Contributor {
            id: "ana".to_owned(),
            name: "Ana".to_owned(),
            avatar: None,
        };
        let mut known = Known::default();
        assert_eq!(known.missing(ids(), start).len(), 2);

        known.people.insert("ana".to_owned(), (start, person));
        assert_eq!(known.missing(ids(), start), ["ion"]);
        assert_eq!(known.missing(ids(), start + FRESH).len(), 2);

        known.refused = Some(start);
        assert!(known.missing(ids(), start).is_empty());
        assert_eq!(known.missing(ids(), start + BREAK), ["ion"]);
    }
}
