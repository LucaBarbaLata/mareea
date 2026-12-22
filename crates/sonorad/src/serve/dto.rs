//! What the UI gets, as it gets it.

use std::collections::HashMap;

use anyhow::Result;
use music::{Album, GenreItem, GenreSection, Playlist, ReleaseType, SavedArtist, Track};
use serde::{Deserialize, Serialize};

use super::ms;

#[derive(Clone, Debug, Serialize)]
pub(super) struct TrackDto {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) artists: String,
    pub(super) album: String,
    pub(super) album_id: Option<String>,
    pub(super) cover: Option<String>,
    pub(super) duration_ms: u64,
    explicit: bool,
    /// How often it was played on Spotify, where that is known: an artist's top songs, an album's.
    #[serde(skip_serializing_if = "Option::is_none")]
    plays: Option<u64>,
    /// When it was liked, in seconds since the epoch (Liked Songs only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) added_at: Option<i64>,
}

pub(super) fn dto(track: &Track) -> TrackDto {
    TrackDto {
        id: track.id.clone().unwrap_or_default(),
        name: track.name.clone(),
        artists: track.artists.clone(),
        album: track.album.clone(),
        album_id: track.album_id.clone(),
        cover: track.cover.clone(),
        duration_ms: ms(track.duration),
        explicit: track.explicit,
        plays: track.playcount,
        added_at: track.added_at,
    }
}

/// The library as the UI gets it, to tell whether a read changed anything.
pub(super) fn shelf_json(list: &[PlaylistDto]) -> String {
    serde_json::to_string(list).unwrap_or_default()
}

/// Where something stands in Spotify's own list of the library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Mark {
    pub(super) pinned: bool,
    /// Its place there: the pinned in their order, then what was played or added last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) recent: Option<u32>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct PlaylistDto {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) owner: String,
    pub(super) cover: Option<String>,
    pub(super) track_count: u32,
    /// Album covers for a playlist without a picture of its own, drawn as a 2x2 mosaic.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) covers: Vec<String>,
    /// Whether the listener can add songs to it (theirs or collaborative).
    editable: bool,
    /// Whether it is the listener's: theirs to rename, and not to take out of the library.
    #[serde(default)]
    pub(super) own: bool,
    #[serde(flatten)]
    pub(super) mark: Mark,
    /// The account that made it; empty where Spotify did not say.
    #[serde(default)]
    owner_id: String,
    /// Whether `owner` is a name: Spotify now and then answers only the account id. The UI gets it
    /// too, so the stash keeps it.
    #[serde(default)]
    pub(super) named: bool,
}

pub(super) fn playlist(p: &Playlist) -> PlaylistDto {
    PlaylistDto {
        id: p.id.clone(),
        name: p.name.clone(),
        owner: p.owner.clone(),
        cover: p.cover.clone(),
        track_count: p.track_count,
        covers: Vec::new(),
        editable: p.takes_tracks(),
        own: p.owned,
        mark: Mark::default(),
        owner_id: p.owner_id.clone(),
        named: p.owner_id.is_empty() || p.owner != p.owner_id,
    }
}

/// What an `ItemDto` is, as a name: an alias, so serde does not take the field for text borrowed
/// from what it reads (it goes by the spelling `&str`), and `item_kind` reads it back.
pub(super) type ItemKind = &'static str;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ItemDto {
    #[serde(deserialize_with = "item_kind")]
    pub(super) kind: ItemKind,
    pub(super) id: String,
    pub(super) name: String,
    subtitle: String,
    pub(super) cover: Option<String>,
    /// The account that made a playlist, where Spotify said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_id: Option<String>,
}

pub(super) fn item(entry: &GenreItem) -> Option<ItemDto> {
    Some(match entry {
        GenreItem::Playlist(p) => ItemDto {
            kind: "playlist",
            id: p.id.clone(),
            name: p.name.clone(),
            subtitle: p.owner.clone(),
            cover: p.cover.clone(),
            owner_id: Some(p.owner_id.clone()).filter(|id| !id.is_empty()),
        },
        GenreItem::Album(a) => ItemDto {
            kind: "album",
            id: a.id.clone(),
            name: a.name.clone(),
            subtitle: a.artists.clone(),
            cover: a.cover.clone(),
            owner_id: None,
        },
        GenreItem::Artist(a) => ItemDto {
            kind: "artist",
            id: a.id.clone(),
            name: a.name.clone(),
            subtitle: "Artist".to_owned(),
            cover: a.cover.clone(),
            owner_id: None,
        },
        GenreItem::Track(t) => ItemDto {
            kind: "track",
            id: t.id.clone()?,
            name: t.name.clone(),
            subtitle: t.artists.clone(),
            cover: t.cover.clone(),
            owner_id: None,
        },
        GenreItem::Genre(g) => ItemDto {
            kind: "genre",
            id: g.id.clone(),
            name: g.name.clone(),
            subtitle: String::new(),
            cover: g.cover.clone(),
            owner_id: None,
        },
    })
}

/// An `ItemDto::kind` read back from the stash, as one of the kinds `item` names.
fn item_kind<'de, D: serde::Deserializer<'de>>(from: D) -> Result<ItemKind, D::Error> {
    let kind = String::deserialize(from)?;
    ["playlist", "album", "artist", "track", "genre"]
        .into_iter()
        .find(|known| *known == kind)
        .ok_or_else(|| serde::de::Error::custom(format!("no card is a {kind}")))
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SectionDto {
    pub(super) title: String,
    items: Vec<ItemDto>,
}

/// A genre's page: its name and its rows, drawn like Home's.
#[derive(Serialize)]
pub(super) struct GenreDto {
    pub(super) name: String,
    pub(super) sections: Vec<SectionDto>,
}

pub(super) fn section(title: &str, items: Vec<ItemDto>) -> SectionDto {
    SectionDto {
        title: title.to_owned(),
        items,
    }
}

/// Browse rows as the UI draws them, without the empty ones and the cards it cannot open.
pub(super) fn sections(list: &[GenreSection]) -> Vec<SectionDto> {
    list.iter()
        .map(|section| SectionDto {
            title: section.title.clone(),
            items: section.items.iter().filter_map(item).collect(),
        })
        .filter(|section| !section.items.is_empty())
        .collect()
}

#[derive(Default, Serialize)]
pub(super) struct SearchDto {
    pub(super) tracks: Vec<TrackDto>,
    pub(super) albums: Vec<Album>,
    pub(super) playlists: Vec<PlaylistDto>,
    pub(super) artists: Vec<SavedArtist>,
}

#[derive(Serialize)]
pub(super) struct ArtistDto {
    /// The most played songs, the first of `play?kind=artist`.
    pub(super) top: Vec<TrackDto>,
    pub(super) albums: Vec<AlbumDto>,
    /// The newest first; the most popular first when there are no albums.
    pub(super) singles: Vec<AlbumDto>,
    /// How many songs playing the artist queues.
    pub(super) count: usize,
    pub(super) listeners: Option<u64>,
    pub(super) bio: Option<String>,
    pub(super) similar: Vec<SavedArtist>,
    /// Releases of others the artist is on.
    pub(super) appears_on: Vec<AlbumDto>,
}

/// What an album's page has under its songs.
#[derive(Default, Serialize)]
pub(super) struct MoreDto {
    /// Who made the album; empty when nothing more is known of them.
    pub(super) artist: String,
    pub(super) albums: Vec<AlbumDto>,
}

/// Someone's profile, for whom made a playlist.
#[derive(Serialize)]
pub(super) struct UserDto {
    pub(super) name: String,
    pub(super) cover: Option<String>,
    pub(super) followers: Option<u64>,
    pub(super) playlists: Vec<PlaylistDto>,
}

#[derive(Serialize)]
pub(super) struct AlbumDto {
    pub(super) id: String,
    pub(super) name: String,
    /// album | ep | single
    pub(super) kind: &'static str,
    year: i32,
    pub(super) artists: String,
    pub(super) cover: Option<String>,
}

/// A saved album or a followed artist, for the Library.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SavedDto {
    pub(super) id: String,
    pub(super) name: String,
    /// Who made the album; empty for an artist.
    pub(super) artists: String,
    pub(super) cover: Option<String>,
    #[serde(flatten)]
    pub(super) mark: Mark,
}

pub(super) fn album_dto(album: &Album) -> AlbumDto {
    AlbumDto {
        id: album.id.clone(),
        name: album.name.clone(),
        kind: match album.release_type {
            ReleaseType::Ep => "ep",
            ReleaseType::Single => "single",
            _ => "album",
        },
        year: album.year,
        artists: album.artists.clone(),
        cover: album.cover.clone(),
    }
}

/// The artist's own albums and EPs, the most popular first: the ones on `popular`, Spotify's own list,
/// in its order, then the rest by weight, and a box set only after the album it is of
/// (`albums_before_box_sets`). An album weighs as its three most popular songs on
/// `songs` (the artist's list, each song once), the first counting most. Releases none of those
/// songs come from, such as a later edition of an album, go last, newest first. An artist with no
/// albums or EPs gets their singles instead.
pub fn popular_albums(releases: Vec<Album>, popular: &[Album], songs: &[Track]) -> Vec<Album> {
    let mut found: HashMap<&str, Vec<u32>> = HashMap::new();
    for song in songs {
        if let Some(album) = song.album_id.as_deref() {
            found.entry(album).or_default().push(song.popularity);
        }
    }
    let weight = |album: &Album| -> u32 {
        let Some(found) = found.get(album.id.as_str()) else {
            return 0;
        };
        let mut found = found.clone();
        found.sort_unstable_by(|a, b| b.cmp(a));
        found.iter().zip([4, 2, 1]).map(|(p, w)| p * w).sum()
    };
    let own = |album: &Album| matches!(album.release_type, ReleaseType::Album | ReleaseType::Ep);
    let mut albums: Vec<Album> = match releases.iter().any(own) {
        true => releases.into_iter().filter(own).collect(),
        false => releases
            .into_iter()
            .filter(|album| album.release_type == ReleaseType::Single)
            .collect(),
    };
    // the releases come newest first and the sort is stable, so ties stay newest first
    albums.sort_by_cached_key(|album| {
        let listed = popular.iter().position(|known| known.id == album.id);
        (
            listed.unwrap_or(usize::MAX),
            std::cmp::Reverse(weight(album)),
        )
    });
    albums_before_box_sets(&mut albums);
    albums
}

/// Puts the plain edition of an album in the place of a box set of it that comes first, and the box
/// set right after. Spotify credits Metallica's best known songs to "Metallica (Remastered Deluxe
/// Box Set)" and lists that one first itself, where a listener looks for the album.
pub(super) fn albums_before_box_sets(albums: &mut Vec<Album>) {
    let boxed = |album: &Album| album.name.to_lowercase().contains("box set");
    let title = |album: &Album| {
        let name = album.name.to_lowercase();
        let end = name.find(['(', '[']).unwrap_or(name.len());
        name[..end].trim().to_owned()
    };
    let live = |album: &Album| {
        let name = album.name.to_lowercase();
        name.split(|c: char| !c.is_alphanumeric())
            .any(|word| word == "live")
    };
    for at in 0..albums.len() {
        if !boxed(&albums[at]) {
            continue;
        }
        let of = title(&albums[at]);
        let same = |album: &Album| !boxed(album) && !live(album) && title(album) == of;
        if of.is_empty() || albums[..at].iter().any(same) {
            continue;
        }
        if let Some(plain) = albums[at..].iter().position(same) {
            let album = albums.remove(at + plain);
            albums.insert(at, album);
        }
    }
}

#[derive(Serialize)]
pub(super) struct MeDto {
    pub(super) id: String,
    pub(super) name: String,
}
