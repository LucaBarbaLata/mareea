//! Synced lyrics held against Spotify's. Sheets timed word by word come from other sources, and
//! each stands some way off the recording Spotify plays, early or late by up to 0.4 s (some
//! songs' lyrics ran behind), so `aligned` moves the one shown to Spotify's.
//!
//! `sonorad lyrics [songs | track id...]` prints how far each source stands from Spotify's for the
//! same songs. It plays nothing.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use music::{
    Lyrics, LyricsHit, LyricsLine, LyricsProvider, LyricsQuery, LyricsWord, MusicApi, Track,
    TrackKey,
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
/// Words closer together than this were not sung but written down wrongly: so many of them in a row,
/// or a whole line of them on average.
const CRAMMED: Duration = Duration::from_millis(60);
const CRAMMED_RUN: usize = 3;
const CRAMMED_LINE: Duration = Duration::from_millis(70);
/// A sheet with more than one such line in this many is wrong in the others as well.
const SOUND: usize = 20;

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

/// Takes out the word times nobody can sing. LrcLib has sheets anyone can send in, and in some the
/// words of a line all light up at once, or half of them after a pause. Such a line is left to its
/// own start and end, and a sheet with too many of them is no longer one timed word by word, so a
/// better one is shown before it. Sources that answer for their sheets (`trust`) are left alone.
pub fn plausible(hits: &mut [LyricsHit]) {
    for hit in hits.iter_mut().filter(|hit| hit.trust == 0) {
        let Lyrics::Synced { lines } = &hit.lyrics else {
            continue;
        };
        let wrong = |line: &LyricsLine| {
            let lanes = line.secondary.iter().map(|lane| &lane.words);
            std::iter::once(&line.words)
                .chain(lanes)
                .flatten()
                .any(|words| crammed(words))
        };
        let worded = lines.iter().filter(|line| line.worded()).count();
        let broken = lines.iter().filter(|line| wrong(line)).count();
        if broken == 0 {
            continue;
        }
        let all = broken * SOUND > worded;
        log::debug!(
            "lyrics: {broken} of {worded} lines of {}'s {} have impossible word times",
            hit.source,
            hit.title
        );
        let mut lines = lines.to_vec();
        for line in lines.iter_mut().filter(|line| all || wrong(line)) {
            line.words = None;
            for lane in &mut line.secondary {
                lane.words = None;
            }
        }
        hit.lyrics = Lyrics::Synced {
            lines: lines.into(),
        };
    }
}

/// Whether the words of a line follow each other faster than anyone sings.
fn crammed(words: &[LyricsWord]) -> bool {
    let starts: Vec<Duration> = words
        .iter()
        .filter(|word| !word.text.trim().is_empty())
        .map(|word| word.start)
        .collect();
    let (Some(first), Some(last)) = (starts.first(), starts.last()) else {
        return false;
    };
    let steps = starts.len() as u32 - 1;
    if steps < 2 {
        return false;
    }
    let mut run = 0;
    let hurried = starts.windows(2).any(|pair| {
        run = match pair[1].saturating_sub(pair[0]) < CRAMMED {
            true => run + 1,
            false => 0,
        };
        run >= CRAMMED_RUN
    });
    hurried || last.saturating_sub(*first) < CRAMMED_LINE * steps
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of `good` lines sung a word every 300 ms and `bad` ones sung all at once.
    fn sheet(good: usize, bad: usize, trust: u32) -> LyricsHit {
        let line = |at: usize, step: u64| {
            let start = Duration::from_secs(at as u64 * 5);
            let word = |n: u64| LyricsWord {
                start: start + Duration::from_millis(n * step),
                end: start + Duration::from_millis(n * step),
                text: format!("w{n} "),
            };
            LyricsLine {
                start,
                text: "w0 w1 w2 w3 w4".to_owned(),
                words: Some((0..5).map(word).collect()),
                ..LyricsLine::default()
            }
        };
        let lines: Vec<LyricsLine> = (0..good + bad)
            .map(|at| line(at, if at < good { 300 } else { 20 }))
            .collect();
        LyricsHit {
            source: "LrcLib",
            trust,
            lyrics: Lyrics::Synced {
                lines: lines.into(),
            },
            instrumental: false,
            title: "Song".to_owned(),
            artist: "Artist".to_owned(),
            album: None,
            duration: None,
            writers: Vec::new(),
        }
    }

    fn worded(hit: &LyricsHit) -> usize {
        let Lyrics::Synced { lines } = &hit.lyrics else {
            return 0;
        };
        lines.iter().filter(|line| line.worded()).count()
    }

    #[test]
    fn word_times_nobody_can_sing_are_left_out() {
        let mut hits = [
            sheet(40, 0, 0),
            sheet(40, 1, 0),
            sheet(38, 6, 0),
            sheet(38, 6, 25),
        ];
        plausible(&mut hits);
        let left: Vec<usize> = hits.iter().map(worded).collect();
        assert_eq!(left, [40, 40, 0, 44], "the last source answers for its own");
    }
}
