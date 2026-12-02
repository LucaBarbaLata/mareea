//! Synced lyrics held against Spotify's. Sheets timed word by word come from other sources, and
//! each stands some way off the recording Spotify plays, early or late by up to 0.4 s (Luca,
//! 2026-12-02: some songs' lyrics ran behind), so `aligned` moves the one shown to Spotify's.
//!
//! `sonorad lyrics [songs | track id...]` prints how far each source stands from Spotify's for the
//! same songs. It plays nothing.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use music::{
    Lyrics, LyricsHit, LyricsProvider, LyricsQuery, LyricsWord, MusicApi, Track, TrackKey,
};

/// How many Liked Songs are looked at unless told otherwise, spread over all of them.
const SONGS: usize = 40;
const TIMEOUT: Duration = Duration::from_secs(10);
/// The source the others are measured against.
const REFERENCE: &str = "Spotify";
/// Fewer lines in common than this say nothing of a sheet's timing.
const COMMON: usize = 6;
/// A sheet whose lines keep their distance from Spotify's this closely only has to be moved.
const STEADY: i64 = 150;
/// One whose lines are strewn wider than this is not the same cut. With no other, Spotify's own is
/// shown.
const STREWN: i64 = 800;
/// One this far off as a whole is of another recording of the song, too.
const FAR: i64 = 1500;
/// A distance nobody sees.
const CLOSE: i64 = 40;

/// The sheet to show of the `ranked` ones: the first that keeps a steady distance from Spotify's
/// among those timed as finely as the best, moved onto Spotify's timing. Without Spotify's sheet, or
/// enough lines in common with it, the best as it is.
pub fn aligned(ranked: &[LyricsHit]) -> Option<LyricsHit> {
    let best = ranked.first()?;
    let reference = ranked
        .iter()
        .find(|hit| hit.source == REFERENCE && hit.lyrics.synced());
    let Some(reference) = reference.filter(|_| best.source != REFERENCE && best.lyrics.synced())
    else {
        return Some(best.clone());
    };
    let measured: Vec<(&LyricsHit, Gap)> = ranked
        .iter()
        .filter(|hit| hit.lyrics.synced() && hit.lyrics.worded() == best.lyrics.worded())
        .filter_map(|hit| Some((hit, gap(&reference.lyrics, &hit.lyrics)?)))
        .collect();
    let comparable = !measured.is_empty();
    let measured: Vec<_> = measured
        .into_iter()
        .filter(|(_, gap)| gap.spread <= STREWN && gap.median.abs() <= FAR)
        .collect();
    let steady = measured.iter().find(|(_, gap)| gap.spread <= STEADY);
    let Some((hit, gap)) = steady.or_else(|| measured.iter().min_by_key(|(_, gap)| gap.spread))
    else {
        return Some(match comparable {
            true => reference.clone(),
            false => best.clone(),
        });
    };
    let mut hit = (*hit).clone();
    if gap.median.abs() >= CLOSE {
        log::info!(
            "lyrics: {}'s of {} moved by {:+} ms onto Spotify's",
            hit.source,
            hit.title,
            -gap.median
        );
        hit.lyrics = moved(&hit.lyrics, -gap.median);
    }
    Some(hit)
}

/// The same lyrics, every time in them `by` ms later (earlier below 0).
fn moved(lyrics: &Lyrics, by: i64) -> Lyrics {
    let Lyrics::Synced { lines } = lyrics else {
        return lyrics.clone();
    };
    let at = |time: &mut Duration| {
        *time = Duration::from_millis((time.as_millis() as i64 + by).max(0) as u64);
    };
    let words = |words: &mut Option<Vec<LyricsWord>>| {
        for word in words.iter_mut().flatten() {
            at(&mut word.start);
            at(&mut word.end);
        }
    };
    let mut lines = lines.to_vec();
    for line in &mut lines {
        at(&mut line.start);
        line.end.iter_mut().for_each(at);
        words(&mut line.words);
        for lane in &mut line.secondary {
            at(&mut lane.start);
            lane.end.iter_mut().for_each(at);
            words(&mut lane.words);
        }
    }
    Lyrics::Synced {
        lines: lines.into(),
    }
}

/// A sheet against the reference, in ms: above 0 its lines come later.
struct Gap {
    median: i64,
    /// The middle half of the lines lies this far apart: wide is another cut of the song, or a
    /// sheet that drifts.
    spread: i64,
    lines: usize,
}

pub async fn run(
    api: Arc<dyn MusicApi>,
    sources: Vec<Arc<dyn LyricsProvider>>,
    priority: &[&str],
    args: &[String],
) -> Result<()> {
    let count = args.first().and_then(|arg| arg.parse().ok());
    let songs = match (count, args.is_empty()) {
        (None, false) => {
            let mut songs = Vec::new();
            for id in args {
                songs.push(api.track(id).await?);
            }
            songs
        }
        (count, _) => {
            let liked = api.saved_tracks().await?;
            let step = (liked.len() / count.unwrap_or(SONGS).max(1)).max(1);
            liked.into_iter().step_by(step).collect()
        }
    };
    let priority: Vec<String> = priority.iter().map(|name| (*name).to_owned()).collect();
    println!("shown\toffset\tspread\tlines\tsong\tall sources (offset/spread, w = word by word)");
    for song in songs {
        let query = query(&song);
        let hits = ask(&sources, &query).await;
        let ranked = logic::lyrics::ordered(&query, hits, &priority, true);
        let mut best: Vec<&LyricsHit> = Vec::new();
        for hit in ranked.iter().filter(|hit| hit.lyrics.synced()) {
            if !best.iter().any(|known| known.source == hit.source) {
                best.push(hit);
            }
        }
        let reference = best.iter().find(|hit| hit.source == REFERENCE).copied();
        let gap = |hit: &LyricsHit| reference.and_then(|known| gap(&known.lyrics, &hit.lyrics));
        let all = best
            .iter()
            .map(|hit| {
                let worded = if hit.lyrics.worded() { "w" } else { "" };
                match gap(hit) {
                    Some(gap) => format!("{}{worded} {:+}/{}", hit.source, gap.median, gap.spread),
                    None => format!("{}{worded} ?", hit.source),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let (shown, at) = match best.first() {
            Some(hit) => (hit.source, gap(hit)),
            None => ("-", None),
        };
        let at = match at {
            Some(gap) => format!("{:+}\t{}\t{}", gap.median, gap.spread, gap.lines),
            None => "?\t?\t?".to_owned(),
        };
        println!("{shown}\t{at}\t{} - {}\t{all}", song.artists, song.name);
    }
    Ok(())
}

fn query(song: &Track) -> LyricsQuery {
    LyricsQuery {
        title: song.name.clone(),
        artist: song.artists.clone(),
        album: (!song.album.is_empty()).then(|| song.album.clone()),
        duration: song.duration,
        track: song.id.clone().map(|id| TrackKey {
            provider: "spotify",
            id,
        }),
    }
}

async fn ask(sources: &[Arc<dyn LyricsProvider>], query: &LyricsQuery) -> Vec<LyricsHit> {
    let mut asks = tokio::task::JoinSet::new();
    for source in sources {
        let (source, query) = (source.clone(), query.clone());
        asks.spawn(async move {
            match tokio::time::timeout(TIMEOUT, source.search(&query)).await {
                Ok(Ok(hits)) => hits,
                Ok(Err(error)) => {
                    log::debug!("{}: {error:#}", source.name());
                    Vec::new()
                }
                Err(_) => Vec::new(),
            }
        });
    }
    let mut hits = Vec::new();
    while let Some(answer) = asks.join_next().await {
        hits.extend(answer.unwrap_or_default());
    }
    hits
}

/// Compares the lines both sheets have, word for word, taking a line sung more than once in order
/// and only when both have it as often.
fn gap(known: &Lyrics, other: &Lyrics) -> Option<Gap> {
    let (known, other) = (starts(known), starts(other));
    let mut gaps: Vec<i64> = known
        .iter()
        .filter_map(|(text, at)| Some((at, other.get(text)?)))
        .filter(|(at, there)| at.len() == there.len())
        .flat_map(|(at, there)| at.iter().zip(there).map(|(a, b)| b - a))
        .collect();
    if gaps.len() < COMMON {
        return None;
    }
    gaps.sort_unstable();
    let at = |part: usize| gaps[(gaps.len() - 1) * part / 4];
    Some(Gap {
        median: at(2),
        spread: at(3) - at(1),
        lines: gaps.len(),
    })
}

/// When each line of a synced sheet starts, in ms, by its text without case or punctuation.
fn starts(lyrics: &Lyrics) -> HashMap<String, Vec<i64>> {
    let mut starts: HashMap<String, Vec<i64>> = HashMap::new();
    if let Lyrics::Synced { lines } = lyrics {
        for line in lines.iter() {
            let text: String = line
                .text
                .chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect();
            if !text.is_empty() {
                starts
                    .entry(text)
                    .or_default()
                    .push(line.start.as_millis() as i64);
            }
        }
    }
    starts
}
