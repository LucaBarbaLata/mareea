//! Recently played: the songs that played here, which Spotify's own list of them is not read for.
//! Each account has its own, kept from run to run in the stash.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use music::Track;

use super::api::{ApiResult, AppState};
use super::dto::{TrackDto, dto};
use super::{App, Inner, locked};

/// How many songs are kept.
const RECENT: usize = 100;
/// A song counts as played once this much of it was heard, or half of a shorter one.
const HEARD_MS: u64 = 30_000;
/// The most one report of the player adds: they come every second, and a longer step is a jump.
const STEP_MS: u64 = 5_000;

/// How much was heard of which song, seeks left out.
#[derive(Default)]
pub(super) struct Listened {
    id: String,
    ms: u64,
}

impl Listened {
    /// Adds what plays between two places of the song `id`; true once, when it counts as played.
    fn on(&mut self, id: &str, from: u64, to: u64, duration: u64) -> bool {
        if self.id != id {
            *self = Self {
                id: id.to_owned(),
                ms: 0,
            };
        }
        let enough = match duration {
            0 => HEARD_MS,
            _ => HEARD_MS.min(duration / 2),
        };
        let before = self.ms;
        self.ms += to.saturating_sub(from).min(STEP_MS);
        before < enough && self.ms >= enough
    }
}

impl App {
    /// The player got from where the status has the current song to `to`.
    pub(super) fn listened(&self, inner: &mut Inner, to: u64) {
        let Some(track) = inner.queue.get(inner.index) else {
            return;
        };
        let Some(id) = track.id.as_deref() else {
            return;
        };
        let (from, duration) = (inner.status.position_ms, inner.status.duration_ms);
        if inner.listened.on(id, from, to, duration) {
            self.played(track);
        }
    }

    /// Puts a song first in Recently played, and tells the UIs unless it was already.
    fn played(&self, track: &Track) {
        let mut recent = locked(&self.recent);
        if recent.first().is_some_and(|first| first.id == track.id) {
            return;
        }
        let before = recent.iter().filter(|other| other.id != track.id);
        *recent = Arc::new(
            std::iter::once(track)
                .chain(before)
                .take(RECENT)
                .cloned()
                .collect(),
        );
        let _ = self
            .tx
            .send(serde_json::json!({ "list": "recent" }).to_string());
    }

    /// The songs that played here, the last one first.
    pub(super) fn recent(&self) -> Arc<Vec<Track>> {
        locked(&self.recent).clone()
    }
}

pub(super) async fn recent_tracks(State(app): AppState) -> ApiResult<Vec<TrackDto>> {
    Ok(Json(app.recent().iter().map(dto).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_counts_once_enough_of_it_was_heard() {
        let mut listened = Listened::default();
        let mut heard = |id, from, to, duration| listened.on(id, from, to, duration);
        assert!((0..29).all(|s| !heard("a", s * 1000, (s + 1) * 1000, 200_000)));
        assert!(heard("a", 29_000, 30_000, 200_000));
        assert!(!heard("a", 30_000, 31_000, 200_000), "only once");
        // skipped through: each jump adds little
        assert!(!heard("b", 0, 120_000, 200_000));
        assert!(!heard("b", 120_000, 60_000, 200_000), "nor does going back");
        // a short one, at its half
        assert!(!heard("c", 0, 4_000, 10_000));
        assert!(heard("c", 4_000, 5_000, 10_000));
    }
}
