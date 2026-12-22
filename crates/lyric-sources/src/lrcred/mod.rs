use std::time::Duration;

use anyhow::{Context as _, Result};
use async_trait::async_trait;
use serde::{Deserialize, Deserializer};

use lyrics::ttml;
use music::{LyricsHit, LyricsProvider, LyricsQuery};

const SOURCE: &str = lyrics::LRC_RED;
const SEARCH: &str = "https://lrc.red/api/v1";
const TRUST: u32 = 180;
/// How many seconds a sheet's track may be longer or shorter and still be the same recording.
const SAME_LENGTH: u64 = 3;
const AGENT: &str = concat!(
    "sonora/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/sonorahq/sonora; team@sonorahq.org)"
);

/// The lrc.red catalogue of Apple Music lyrics. Its terms ask every client to name itself with a
/// link and a contact email in the User-Agent.
pub struct LrcRed {
    http: reqwest::Client,
}

impl LrcRed {
    /// Sends every request through `http`, which the app shares between its lyrics sources.
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    /// Searches the catalogue by title, artist and length, narrowed to `album` when given. The
    /// catalogue may name an album edition differently, so a caller can retry without it.
    async fn find(&self, query: &LyricsQuery, album: Option<&str>) -> Result<Vec<Match>> {
        let duration = query.duration.as_secs().to_string();
        let mut params = vec![
            ("track", query.title.as_str()),
            ("artist", query.artist.as_str()),
        ];
        if let Some(album) = album {
            params.push(("album", album));
        }
        if !query.duration.is_zero() {
            params.push(("duration", duration.as_str()));
        }

        let response = self
            .http
            .get(SEARCH)
            .query(&params)
            .header("User-Agent", AGENT)
            .send()
            .await
            .context("cannot reach the apple lyrics catalogue")?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        if !status.is_success() {
            anyhow::bail!("the apple lyrics catalogue answered with status {status}");
        }
        let found: Found = response
            .json()
            .await
            .context("cannot read the apple lyrics catalogue response")?;
        Ok(found.results)
    }

    async fn sheet(&self, url: &str) -> Result<String> {
        if !url.starts_with("https://") {
            anyhow::bail!("the apple lyrics catalogue offered an insecure sheet");
        }
        let response = self
            .http
            .get(url)
            .header("User-Agent", AGENT)
            .send()
            .await
            .context("cannot reach the apple lyrics sheet")?;
        let status = response.status();
        if !status.is_success() {
            anyhow::bail!("the apple lyrics sheet answered with status {status}");
        }
        response
            .text()
            .await
            .context("cannot read the apple lyrics sheet")
    }
}

#[derive(Deserialize)]
struct Found {
    #[serde(default)]
    results: Vec<Match>,
}

#[derive(Deserialize)]
struct Match {
    #[serde(default, deserialize_with = "or_default")]
    track_name: String,
    #[serde(default, deserialize_with = "or_default")]
    artist_name: String,
    #[serde(default, deserialize_with = "or_default")]
    album_name: String,
    #[serde(default, deserialize_with = "or_default")]
    duration: u64,
    #[serde(default, deserialize_with = "or_default")]
    timing_type: String,
    #[serde(rename = "lyricsUrl")]
    lyrics_url: Option<String>,
}

impl Match {
    fn worded(&self) -> bool {
        self.timing_type == "word" || self.timing_type == "syllable"
    }

    /// Whether it runs as long as the track does, where both are known. A live recording or a remix
    /// of the song goes by the same name and does not.
    fn as_long(&self, query: &LyricsQuery) -> bool {
        self.duration == 0
            || query.duration.is_zero()
            || self.duration.abs_diff(query.duration.as_secs()) <= SAME_LENGTH
    }
}

/// Puts the sheets for the very track first: of its length, then under its exact title, then timed
/// word by word.
fn sort(found: &mut [Match], query: &LyricsQuery) {
    let title = query.title.to_lowercase();
    found.sort_by_key(|found| {
        (
            !found.as_long(query),
            found.track_name.to_lowercase() != title,
            !found.worded(),
        )
    });
}

/// A field the catalogue leaves empty, as the album of many a live recording, reads as its default:
/// one such result would otherwise cost the whole answer.
fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[async_trait]
impl LyricsProvider for LrcRed {
    fn name(&self) -> &'static str {
        SOURCE
    }

    async fn search(&self, query: &LyricsQuery) -> Result<Vec<LyricsHit>> {
        let album = query.album.as_deref().filter(|album| !album.is_empty());
        let mut found = self.find(query, album).await?;
        if album.is_some() && !found.iter().any(|found| found.as_long(query)) {
            log::debug!(
                "lyrics: apple catalogue found no album match for {}, retrying without the album",
                query.title
            );
            found.extend(self.find(query, None).await?);
        }
        sort(&mut found, query);
        let Some((best, url)) = found
            .iter()
            .find_map(|found| Some((found, found.lyrics_url.as_deref()?)))
        else {
            return Ok(Vec::new());
        };

        let sheet = ttml::parse(&self.sheet(url).await?)?;
        if sheet.lyrics.is_empty() {
            return Ok(Vec::new());
        }

        Ok(vec![LyricsHit {
            source: SOURCE,
            trust: TRUST,
            lyrics: sheet.lyrics,
            instrumental: false,
            title: best.track_name.clone(),
            artist: best.artist_name.clone(),
            album: (!best.album_name.is_empty()).then(|| best.album_name.clone()),
            duration: (best.duration > 0).then(|| Duration::from_secs(best.duration)),
            writers: sheet.writers,
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_track_itself_and_reads_past_an_empty_album() {
        let answer = r#"{"results": [
            {"track_name": "Song (Live)", "album_name": null, "duration": 221, "timing_type": "word"},
            {"track_name": "Song (Remix)", "album_name": null, "duration": 214, "timing_type": "word"},
            {"track_name": "Song", "album_name": "Album", "duration": 214, "timing_type": "line"},
            {"track_name": "Song", "album_name": "Album", "duration": 213, "timing_type": "word"}
        ]}"#;
        let mut found = serde_json::from_str::<Found>(answer)
            .expect("an empty album is no error")
            .results;
        let query = LyricsQuery {
            title: "song".to_owned(),
            artist: "Artist".to_owned(),
            album: None,
            duration: Duration::from_millis(213_933),
            track: None,
        };
        sort(&mut found, &query);
        let order: Vec<_> = found
            .iter()
            .map(|found| (found.track_name.as_str(), found.duration))
            .collect();
        assert_eq!(
            order,
            [
                ("Song", 213),
                ("Song", 214),
                ("Song (Remix)", 214),
                ("Song (Live)", 221)
            ]
        );
    }
}
