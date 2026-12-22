//! New releases from the artists the listener follows, for a row on Home. Spotify has no one answer
//! with them, so each artist is asked in turn, once a day, in the background; what was found is kept
//! from run to run in the stash.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow};
use music::{Album, GenreItem, ReleaseType, Track};
use serde::{Deserialize, Serialize};

use super::dto::{ItemDto, SectionDto, item, section};
use super::library::Saves;
use super::pages::ARTIST_KNOWN;
use super::{App, locked};

const TITLE: &str = "New from artists you follow";
/// How long a release stays new.
const NEW_DAYS: u64 = 28;
/// The most of one artist's, some of whom put out a single a week, and of all of them.
const OF_ONE: usize = 3;
const LISTED: usize = 20;
/// How long into a run the first look is, when Home and what is read ahead are done.
pub(super) const FIRST_LOOK: Duration = Duration::from_secs(60);
/// The wait between two artists, to stay out of the way of what the listener asks for.
pub(super) const BETWEEN: Duration = Duration::from_millis(1500);
/// How often a run looks whether it is time again, and how old the last look is by then: a little
/// less than a day, for a TV turned on at about the same time each evening.
const LOOK_AGAIN: Duration = Duration::from_secs(60 * 60);
const STALE: u64 = 20 * 60 * 60;
const DAY: u64 = 24 * 60 * 60;

/// What the last look found.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Releases {
    /// When it was, in seconds since the epoch.
    at: u64,
    /// The artists followed then, by id, in order.
    artists: Vec<String>,
    /// The newest first.
    found: Vec<Release>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Release {
    /// The followed artist it was found with.
    of: String,
    /// As `2026-12-22`.
    date: String,
    item: ItemDto,
}

impl App {
    /// Looks for new releases for as long as the run lasts.
    pub(super) async fn watch_releases(self: Arc<Self>, first: Duration, between: Duration) {
        tokio::time::sleep(first).await;
        loop {
            if let Err(error) = self.look_for_releases(between).await {
                log::warn!("releases: cannot look for new ones: {error:#}");
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        }
    }

    /// Asks every followed artist, unless that was done lately for the same ones, and tells the UIs
    /// when Home's row is another one now.
    pub(super) async fn look_for_releases(self: &Arc<Self>, between: Duration) -> Result<()> {
        let mut artists: Vec<String> = self
            .saved(Saves::Artists)
            .await?
            .iter()
            .map(|artist| artist.id.clone())
            .collect();
        artists.sort();
        let last = locked(&self.releases).clone();
        let now = now();
        if last.artists == artists && now.saturating_sub(last.at) < STALE {
            return Ok(());
        }
        let known = vec![Track::default(); ARTIST_KNOWN];
        let mut found = Vec::new();
        let mut failed = 0;
        for (turn, id) in artists.iter().enumerate() {
            if turn > 0 {
                tokio::time::sleep(between).await;
            }
            match self.api.artist_catalogue(id, &known).await {
                Ok(catalogue) => found.extend(new_of(id, &catalogue.albums, now)),
                Err(error) => {
                    log::debug!("releases: artist {id} did not answer: {error:#}");
                    failed += 1;
                    found.extend(last.found.iter().filter(|old| old.of == *id).cloned());
                }
            }
        }
        if failed > 0 && failed == artists.len() {
            return Err(anyhow!("none of {failed} artists answered"));
        }
        found.sort_by(|a, b| b.date.cmp(&a.date));
        let mut seen = HashSet::new();
        found.retain(|release| seen.insert(release.item.id.clone()));
        log::info!(
            "releases: {} new from {} artists, {failed} did not answer",
            found.len(),
            artists.len()
        );
        let before = self.new_releases();
        *locked(&self.releases) = Arc::new(Releases {
            at: now,
            artists,
            found,
        });
        let after = self.new_releases();
        if serde_json::to_string(&before)? != serde_json::to_string(&after)? {
            let _ = self.tx.send(r#"{"list":"home"}"#.to_owned());
        }
        Ok(())
    }

    /// Home's row of them, without those that are not new any more; none when there are none.
    pub(super) fn new_releases(&self) -> Option<SectionDto> {
        let releases = locked(&self.releases).clone();
        let since = date(now().saturating_sub(NEW_DAYS * DAY));
        let items: Vec<ItemDto> = releases
            .found
            .iter()
            .filter(|release| release.date >= since)
            .take(LISTED)
            .map(|release| release.item.clone())
            .collect();
        (!items.is_empty()).then(|| section(TITLE, items))
    }
}

/// The artist's releases that are out and new at `now`. One with only a year or a month for a date is
/// an old one put up again, or not known well enough.
fn new_of(artist: &str, albums: &[Album], now: u64) -> Vec<Release> {
    let (since, today) = (date(now.saturating_sub(NEW_DAYS * DAY)), date(now));
    let mut new: Vec<&Album> = albums
        .iter()
        .filter(|album| {
            matches!(
                album.release_type,
                ReleaseType::Album | ReleaseType::Ep | ReleaseType::Single
            ) && album.release_date.len() == today.len()
                && (since.as_str()..=today.as_str()).contains(&album.release_date.as_str())
        })
        .collect();
    new.sort_by(|a, b| b.release_date.cmp(&a.release_date));
    new.into_iter()
        .take(OF_ONE)
        .filter_map(|album| {
            Some(Release {
                of: artist.to_owned(),
                date: album.release_date.clone(),
                item: item(&GenreItem::Album(album.clone()))?,
            })
        })
        .collect()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The day `secs` after the epoch falls on, as Spotify writes a release's.
fn date(secs: u64) -> String {
    // counted in years from March on, so a leap day is a year's last
    let days = secs / DAY + 719_468;
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let (month, next) = match month {
        0..10 => (month + 3, 0),
        _ => (month - 9, 1),
    };
    format!("{:04}-{month:02}-{day:02}", era * 400 + year + next)
}

/// The day so many days ago, for made-up releases.
#[cfg(test)]
pub(super) fn days_ago(days: u64) -> String {
    date(now() - days * DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_as_spotify_does() {
        for (secs, day) in [
            (0, "1970-01-01"),
            (951_782_400, "2000-02-29"),
            (951_868_800, "2000-03-01"),
            (1_735_689_599, "2024-12-31"),
            (1_735_689_600, "2025-01-01"),
            (1_798_000_000, "2026-12-23"),
        ] {
            assert_eq!(date(secs), day);
        }
    }

    #[test]
    fn only_what_is_out_and_new_counts_a_few_of_each_artist() {
        let now = 1_798_000_000; // 2026-12-23
        let release = |date: &str, release_type| Album {
            id: date.to_owned(),
            release_date: date.to_owned(),
            release_type,
            ..Album::default()
        };
        let albums = [
            release("2026-12-24", ReleaseType::Album),
            release("2026-11-25", ReleaseType::Single),
            release("2026-11-24", ReleaseType::Single),
            release("2026-12-23", ReleaseType::Ep),
            release("2026-12-20", ReleaseType::Compilation),
            release("2026-12", ReleaseType::Album),
            release("2026", ReleaseType::Album),
            release("2026-12-10", ReleaseType::Album),
        ];
        let dates = |albums: &[Album]| -> Vec<String> {
            let new = new_of("a", albums, now);
            new.into_iter().map(|release| release.date).collect()
        };
        assert_eq!(dates(&albums), ["2026-12-23", "2026-12-10", "2026-11-25"]);
        let many: Vec<Album> = (1..9)
            .map(|day| release(&format!("2026-12-0{day}"), ReleaseType::Single))
            .collect();
        assert_eq!(dates(&many), ["2026-12-08", "2026-12-07", "2026-12-06"]);
    }
}
