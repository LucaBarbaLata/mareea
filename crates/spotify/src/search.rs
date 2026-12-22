use anyhow::{Context as _, Result};
use librespot_core::Session;
use music::Track;

use crate::collection;
use crate::pace::paced;
use crate::pathfinder;

const TRACK_PREFIX: &str = "spotify:track:";

/// The page `page` of the songs `query` finds, from 0; empty past the last. The first is the context
/// Spotify plays a search from, which goes no further than its ~20 songs, so the others are the
/// search page's own. That one has its own order: a later page can hold songs of an earlier one, and
/// the second starts from its beginning, so none it has first is missed.
pub async fn search(session: &Session, query: &str, page: usize) -> Result<Vec<Track>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }

    let mut uris = match page {
        0 => context(session, query).await?,
        1 => {
            let (first, second) = tokio::try_join!(
                pathfinder::search_songs(session, query, 0),
                pathfinder::search_songs(session, query, 1),
            )?;
            [first, second].concat()
        }
        _ => pathfinder::search_songs(session, query, page).await?,
    };
    uris.retain(|uri| uri.starts_with(TRACK_PREFIX));
    if uris.is_empty() {
        return Ok(Vec::new());
    }

    let known = collection::metadata(session, &uris).await?;
    Ok(uris
        .iter()
        .filter_map(|uri| known.get(uri).cloned())
        .collect())
}

async fn context(session: &Session, query: &str) -> Result<Vec<String>> {
    let uri = format!("spotify:search:{}", escaped(query));
    let context = paced(|| session.spclient().get_context(&uri))
        .await
        .context("cannot resolve the search context")?;
    Ok(context
        .pages
        .iter()
        .flat_map(|page| page.tracks.iter())
        .filter_map(|track| track.uri.clone())
        .collect())
}

fn escaped(query: &str) -> String {
    query
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            b' ' => "+".to_owned(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::escaped;

    #[test]
    fn keeps_latin_and_folds_spaces() {
        assert_eq!(escaped("queen bohemian"), "queen+bohemian");
    }

    #[test]
    fn percent_encodes_utf8() {
        assert_eq!(escaped("дора"), "%D0%B4%D0%BE%D1%80%D0%B0");
        assert_eq!(escaped("sigur rós"), "sigur+r%C3%B3s");
    }
}
