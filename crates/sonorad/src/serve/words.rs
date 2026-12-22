//! The lyrics: the best sheet the sources have for a song, word by word where there is one.

use std::sync::Arc;
use std::time::{Duration, Instant};

use music::{
    Lyrics, LyricsHit, LyricsLine, LyricsProvider, LyricsQuery, LyricsWord, Track, TrackKey,
};
use serde::{Deserialize, Serialize};

use super::{App, LYRICS_KEPT, locked, ms, reqwest_client};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct WordDto {
    pub(super) s: u64,
    pub(super) e: u64,
    pub(super) t: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct LaneDto {
    pub(super) s: u64,
    pub(super) e: Option<u64>,
    pub(super) t: String,
    pub(super) w: Option<Vec<WordDto>>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct LineDto {
    pub(super) s: u64,
    pub(super) e: Option<u64>,
    pub(super) t: String,
    pub(super) w: Option<Vec<WordDto>>,
    /// Background vocals sung with this line.
    bg: Vec<LaneDto>,
    /// A second singer, shown on the other side.
    counter: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct LyricsDto {
    pub(super) id: String,
    source: Option<String>,
    /// The service a sheet came through when its terms ask to be named (lrc.red).
    credit: Option<String>,
    /// The song's writers, when the sheet names them.
    writers: Vec<String>,
    synced: bool,
    pub(super) lines: Vec<LineDto>,
    pub(super) plain: Option<String>,
    /// Nothing was found, but a source did not answer: worth asking again.
    pub(super) again: bool,
}

impl App {
    /// Asks every lyrics source at once and keeps the best sheet, as Sonora ranks them. That a song
    /// has none is kept only when every source said so, not when one could not be reached.
    pub(super) async fn lyrics_for(&self, track: &Track) -> Arc<LyricsDto> {
        let id = track.id.clone().unwrap_or_default();
        if let Some((_, found)) = locked(&self.lyrics_cache).get(&id) {
            return found.clone();
        }
        let query = LyricsQuery {
            title: track.name.clone(),
            artist: track.artists.clone(),
            album: (!track.album.is_empty()).then(|| track.album.clone()),
            duration: track.duration,
            track: Some(TrackKey {
                provider: "spotify",
                id: id.clone(),
            }),
        };
        let mut asks = tokio::task::JoinSet::new();
        for source in &self.lyric_sources {
            let source = source.clone();
            let query = query.clone();
            asks.spawn(
                async move { tokio::time::timeout(LYRICS_TIMEOUT, source.search(&query)).await },
            );
        }
        let mut hits = Vec::new();
        let mut silent = 0;
        while let Some(answer) = asks.join_next().await {
            silent += 1;
            match answer {
                Ok(Ok(Ok(found))) => {
                    silent -= 1;
                    hits.extend(found);
                }
                Ok(Ok(Err(error))) => log::debug!("serve: a lyrics source failed: {error:#}"),
                Ok(Err(_)) => log::debug!("serve: a lyrics source timed out"),
                Err(error) => log::debug!("serve: a lyrics task failed: {error}"),
            }
        }
        let priority: Vec<String> = LYRICS_PRIORITY.iter().map(|s| (*s).to_owned()).collect();
        crate::sheets::plausible(&mut hits);
        let ranked = logic::lyrics::ordered(&query, hits, &priority, true);
        let shown = crate::sheets::aligned(&ranked);
        let mut sheet = lyrics_dto(&id, shown.as_ref());
        if shown.is_none() && silent > 0 {
            log::info!(
                "serve: no lyrics of {}, {silent} sources did not answer",
                track.name
            );
            sheet.again = true;
            return Arc::new(sheet);
        }
        let sheet = Arc::new(sheet);
        let mut kept = locked(&self.lyrics_cache);
        if kept.len() >= LYRICS_KEPT
            && let Some(oldest) = kept
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(id, _)| id.clone())
        {
            kept.remove(&oldest);
        }
        kept.insert(id, (Instant::now(), sheet.clone()));
        sheet
    }
}

/// Sonora's default lyrics order for the sources sonorad asks.
pub const LYRICS_PRIORITY: [&str; 4] = ["Spotify", "Apple Music", "Musixmatch", "LrcLib"];

const LYRICS_TIMEOUT: Duration = Duration::from_secs(8);

pub(super) fn words(list: &Option<Vec<LyricsWord>>) -> Option<Vec<WordDto>> {
    list.as_ref().map(|words| {
        words
            .iter()
            .map(|w| WordDto {
                s: ms(w.start),
                e: ms(w.end),
                t: w.text.clone(),
            })
            .collect()
    })
}

pub(super) fn line(l: &LyricsLine) -> LineDto {
    LineDto {
        s: ms(l.start),
        e: l.end.map(ms),
        t: l.text.clone(),
        w: words(&l.words),
        bg: l
            .secondary
            .iter()
            .map(|lane| LaneDto {
                s: ms(lane.start),
                e: lane.end.map(ms),
                t: lane.text.clone(),
                w: words(&lane.words),
            })
            .collect(),
        counter: !l.voice.lead(),
    }
}

fn lyrics_dto(id: &str, hit: Option<&LyricsHit>) -> LyricsDto {
    let mut out = LyricsDto {
        id: id.to_owned(),
        source: None,
        credit: None,
        writers: Vec::new(),
        synced: false,
        lines: Vec::new(),
        plain: None,
        again: false,
    };
    let Some(hit) = hit else {
        return out;
    };
    out.source = Some(hit.source.to_owned());
    out.credit = lyrics::credit(hit.source).map(|c| c.name.to_owned());
    out.writers = hit.writers.clone();
    match &hit.lyrics {
        Lyrics::Synced { lines } => {
            out.synced = true;
            out.lines = lines.iter().map(line).collect();
        }
        Lyrics::Plain { text, .. } => {
            out.plain = (!text.trim().is_empty()).then(|| text.clone());
        }
    }
    out
}

pub fn lyric_sources() -> Vec<Arc<dyn LyricsProvider>> {
    let http = reqwest_client();
    vec![
        Arc::new(spotify::SpotifyLyrics::from_env()),
        Arc::new(lyric_sources::lrcred::LrcRed::new(http.clone())),
        Arc::new(lyric_sources::musixmatch::Musixmatch::new(http.clone())),
        Arc::new(lyric_sources::lrclib::LrcLib::new(http)),
    ]
}
