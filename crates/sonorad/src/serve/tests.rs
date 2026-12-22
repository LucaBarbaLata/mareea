//! The queue, the sleep timer, the volume's limits, the stash and the API, on a made-up Spotify and a
//! player that only notes what it is asked.

use anyhow::anyhow;
use async_trait::async_trait;
use music::{
    Album, AlbumDetail, Artist, ArtistProfile, MediaKind, PlaybackEvent, Playlist, PlaylistDetail,
    SavedArtist, UserProfile,
};

use super::api::routes;
use super::dto::albums_before_box_sets;
use super::lists::{list_key, newest_first, same_tracks};
use super::warm::Stash;
use super::*;

/// What the player was asked, in order: `load a`, `hold a` (loaded paused), `play`, `pause`, `seek 0`.
type Asked = Arc<Mutex<Vec<String>>>;

struct Deck(Asked);

impl Deck {
    fn note(&self, what: String) {
        locked(&self.0).push(what);
    }
}

impl Player for Deck {
    fn load(&self, id: &str, _: Duration, _: bool) -> Result<()> {
        self.note(format!("load {id}"));
        Ok(())
    }
    fn load_paused_at(&self, id: &str, _: Duration) -> Result<()> {
        self.note(format!("hold {id}"));
        Ok(())
    }
    fn preload(&self, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
    fn play(&self) {
        self.note("play".to_owned());
    }
    fn pause(&self) {
        self.note("pause".to_owned());
    }
    fn seek(&self, at: Duration) {
        self.note(format!("seek {}", at.as_millis()));
    }
    fn set_gain(&self, _: f32) {}
}

/// A Spotify with one playlist, `mix`, and nothing else in it.
struct Shop;

const NOTHING: &str = "the made-up Spotify has nothing of this";

#[async_trait]
impl MusicApi for Shop {
    fn share_url(&self, _: MediaKind, _: &str) -> Option<String> {
        None
    }
    async fn profile(&self) -> Result<UserProfile> {
        Err(anyhow!(NOTHING))
    }
    async fn artist(&self, _: &str) -> Result<Artist> {
        Err(anyhow!(NOTHING))
    }
    async fn artist_profile(&self, _: &str) -> Result<ArtistProfile> {
        Err(anyhow!(NOTHING))
    }
    async fn artist_images(&self, _: Vec<String>) -> Result<HashMap<String, String>> {
        Ok(HashMap::new())
    }
    async fn saved_tracks(&self) -> Result<Vec<Track>> {
        Ok(Vec::new())
    }
    async fn set_track_saved(&self, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
    async fn track(&self, id: &str) -> Result<Track> {
        Ok(song(id))
    }
    async fn track_playcount(&self, _: &str) -> Result<Option<u64>> {
        Ok(None)
    }
    async fn playlists(&self) -> Result<Vec<Playlist>> {
        Ok(Vec::new())
    }
    async fn create_playlist(&self, _: &str) -> Result<String> {
        Err(anyhow!(NOTHING))
    }
    async fn rename_playlist(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    async fn delete_playlist(&self, _: &str) -> Result<()> {
        Err(anyhow!(NOTHING))
    }
    async fn remove_playlist_from_library(&self, _: &str) -> Result<()> {
        Ok(())
    }
    async fn add_playlist_to_library(&self, _: &str) -> Result<()> {
        Ok(())
    }
    async fn set_playlist_public(&self, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
    async fn add_track_to_playlist(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    async fn remove_track_from_playlist(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    async fn saved_albums(&self) -> Result<Vec<Album>> {
        Ok(Vec::new())
    }
    async fn set_album_saved(&self, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
    async fn saved_artists(&self) -> Result<Vec<SavedArtist>> {
        Ok(Vec::new())
    }
    async fn set_artist_saved(&self, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
    async fn album(&self, _: &str) -> Result<AlbumDetail> {
        Err(anyhow!(NOTHING))
    }
    async fn album_tracks(&self, _: &str) -> Result<Vec<Track>> {
        Err(anyhow!(NOTHING))
    }
    async fn playlist(&self, _: &str) -> Result<PlaylistDetail> {
        Err(anyhow!(NOTHING))
    }
    async fn playlist_tracks(&self, id: &str) -> Result<Vec<Track>> {
        match id {
            "mix" => Ok(songs("abcd")),
            _ => Err(anyhow!(NOTHING)),
        }
    }
    async fn playlist_covers(&self, _: &str, _: usize) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
    async fn track_radio(&self, _: &str, _: Option<&str>) -> Result<(Vec<Track>, Option<String>)> {
        Err(anyhow!(NOTHING))
    }
    async fn search(&self, _: &str) -> Result<Vec<Track>> {
        Ok(Vec::new())
    }
}

fn song(id: &str) -> Track {
    Track {
        id: Some(id.to_owned()),
        name: format!("Song {id}"),
        playable: true,
        duration: Duration::from_secs(200),
        ..Track::default()
    }
}

/// A song for each letter.
fn songs(letters: &str) -> Vec<Track> {
    letters.chars().map(|c| song(&c.to_string())).collect()
}

fn app() -> (Arc<App>, Asked) {
    // as main does, before anything makes an HTTP client; the second time it says it is there already
    let _ = rustls::crypto::ring::default_provider().install_default();
    let asked = Asked::default();
    let app = App::new(
        MeDto {
            id: "me".to_owned(),
            name: "Me".to_owned(),
        },
        Arc::new(Shop),
        Box::new(Deck(asked.clone())),
        None,
        None,
        Settings::default(),
        false,
    );
    (Arc::new(app), asked)
}

/// The app playing the songs of `letters` from the first.
fn playing(letters: &str) -> (Arc<App>, Asked) {
    let (app, asked) = app();
    app.start(songs(letters), 0, None, None, None).unwrap();
    heard(&app, 0);
    locked(&asked).clear();
    (app, asked)
}

/// The player reports that the current song plays, `secs` in.
fn heard(app: &Arc<App>, secs: u64) {
    let id = app.status().track.map(|track| track.id);
    let at = Duration::from_secs(secs);
    app.on_event(PlaybackEvent::Playing { id, at });
}

/// The player reports that the current song is over.
fn over(app: &Arc<App>) {
    let id = app.status().track.map(|track| track.id);
    app.on_event(PlaybackEvent::Ended { id });
}

fn unplayable(app: &Arc<App>) {
    let id = app.status().track.map(|track| track.id);
    app.on_event(PlaybackEvent::Unavailable {
        id,
        timed_out: false,
    });
}

/// The queue's songs as letters.
fn queue(app: &App) -> String {
    let inner = app.lock();
    inner.queue.iter().filter_map(|t| t.id.clone()).collect()
}

fn now(app: &App) -> String {
    app.status().track.map(|track| track.id).unwrap_or_default()
}

fn asked(asked: &Asked) -> Vec<String> {
    std::mem::take(&mut *locked(asked))
}

// ---------- the queue ----------

#[test]
fn a_song_that_ends_goes_on_to_the_next() {
    let (app, deck) = playing("abc");
    over(&app);
    assert_eq!(
        (now(&app).as_str(), asked(&deck)),
        ("b", vec!["load b".to_owned()])
    );
    app.step(true).unwrap();
    over(&app);
    assert_eq!(app.status().state, "idle", "nothing is left to play");
}

#[test]
fn repeat_starts_over_and_repeats_one() {
    let (app, _) = playing("ab");
    app.set_repeat(Repeat::One);
    assert!(app.status().next.is_none());
    over(&app);
    assert_eq!(now(&app), "a");
    app.step(true).unwrap();
    assert_eq!(now(&app), "b", "Next leaves a repeated song");
    app.set_repeat(Repeat::All);
    assert_eq!(app.status().next.map(|t| t.id).as_deref(), Some("a"));
    over(&app);
    assert_eq!(now(&app), "a");
}

#[test]
fn queued_songs_come_in_the_order_they_were_queued() {
    let (app, _) = playing("abc");
    app.enqueue(song("x"), false);
    app.enqueue(song("y"), false);
    app.enqueue(song("z"), true);
    assert_eq!(queue(&app), "azxybc");
    app.step(true).unwrap();
    app.enqueue(song("w"), false);
    assert_eq!(queue(&app), "azxywbc", "after those still waiting");
}

#[test]
fn shuffle_keeps_what_was_queued_next_and_comes_back() {
    let (app, _) = playing("abcdefgh");
    app.enqueue(song("x"), false);
    app.set_shuffle(true);
    let shuffled = queue(&app);
    assert!(shuffled.starts_with("ax"), "{shuffled}");
    let mut letters: Vec<char> = shuffled.chars().collect();
    letters.sort_unstable();
    assert_eq!(letters.into_iter().collect::<String>(), "abcdefghx");
    app.set_shuffle(false);
    assert_eq!(
        (queue(&app).as_str(), now(&app).as_str()),
        ("axbcdefgh", "a")
    );
}

#[test]
fn previous_starts_the_song_over_first() {
    let (app, deck) = playing("ab");
    over(&app);
    heard(&app, 10);
    asked(&deck);
    app.step(false).unwrap();
    assert_eq!(asked(&deck), ["seek 0"]);
    heard(&app, 1);
    app.step(false).unwrap();
    assert_eq!(asked(&deck), ["load a"]);
}

#[test]
fn a_jump_finds_the_song_where_it_is_by_now() {
    let (app, _) = playing("abcd");
    app.enqueue(song("x"), true);
    app.jump(2, Some("c")).unwrap();
    assert_eq!((now(&app).as_str(), app.status().index), ("c", 3));
    assert!(app.jump(1, Some("gone")).is_err());
    assert!(app.jump(9, None).is_err());
}

#[test]
fn a_late_word_of_the_song_before_changes_nothing() {
    let (app, _) = playing("ab");
    over(&app);
    app.on_event(PlaybackEvent::Paused {
        id: Some("a".to_owned()),
        at: Duration::ZERO,
    });
    assert_eq!((now(&app).as_str(), app.status().state), ("b", "loading"));
}

#[test]
fn songs_that_cannot_be_played_here_are_left_out() {
    let (app, _) = app();
    let mut list = songs("abc");
    list[1].playable = false;
    app.start(list, 0, None, None, None).unwrap();
    assert_eq!(queue(&app), "ac");
    assert!(app.start(Vec::new(), 0, None, None, None).is_err());
}

#[tokio::test]
async fn the_last_song_that_fails_stops_and_play_tries_it_again() {
    let (app, deck) = playing("a");
    unplayable(&app);
    assert_eq!(app.status().state, "paused");
    assert_eq!(asked(&deck), Vec::<String>::new());
    app.resume().unwrap();
    assert_eq!(asked(&deck), ["load a"]);
}

// ---------- the sleep timer ----------

#[tokio::test]
async fn the_timer_lets_the_song_end_and_holds_the_next() {
    let (app, deck) = playing("abc");
    app.set_sleep(Some(Sleep::At(Instant::now())));
    for _ in 0..50 {
        if matches!(app.lock().sleep, Some(Sleep::Song(_))) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(app.status().sleep.map(|sleep| sleep.left_ms), Some(0));
    assert_eq!(asked(&deck), Vec::<String>::new(), "the song plays on");
    over(&app);
    assert_eq!(asked(&deck), ["hold b"], "the next one is there, paused");
    assert_eq!(
        (app.status().state, app.status().sleep.is_none()),
        ("paused", true)
    );
}

#[tokio::test]
async fn a_timer_taken_back_stops_nothing() {
    let (app, _) = playing("ab");
    app.set_sleep(Some(Sleep::Song(Duration::ZERO)));
    app.set_sleep(None);
    over(&app);
    assert_eq!((now(&app).as_str(), app.status().state), ("b", "loading"));
}

// ---------- the volume ----------

/// The TV must never get loud by itself: whatever is asked, it goes up a little at a time and stops
/// at the listener's limit.
#[test]
fn the_slider_never_jumps_up_or_past_its_limit() {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-6;
    assert!(near(slider_volume(0.0, 1.0, 0.4), 0.1));
    assert!(near(slider_volume(0.35, 1.0, 0.4), 0.4));
    assert!(near(slider_volume(0.4, 0.5, 0.4), 0.4));
    assert!(
        near(slider_volume(0.6, 1.0, 0.4), 0.6),
        "set louder by the remote, it stays"
    );
    assert!(
        near(slider_volume(0.6, 0.05, 0.4), 0.05),
        "down as far as asked"
    );
    let mut level = 0.0;
    for _ in 0..100 {
        level = slider_volume(level, 1.0, 0.4);
    }
    assert!(level <= 0.4 + 1e-6, "{level}");
}

// ---------- lists ----------

#[test]
fn liked_songs_come_newest_first() {
    let mut list = songs("abc");
    list[0].added_at = Some(1);
    list[2].added_at = Some(9);
    let ids: String = newest_first(list)
        .into_iter()
        .filter_map(|t| t.id)
        .collect();
    assert_eq!(ids, "cab", "the undated one last");
}

#[test]
fn an_album_comes_before_its_box_set() {
    let album = |name: &str| Album {
        id: name.to_owned(),
        name: name.to_owned(),
        ..Album::default()
    };
    let mut albums = vec![
        album("Metallica (Remastered Deluxe Box Set)"),
        album("Metallica (Live)"),
        album("Master Of Puppets"),
        album("Metallica (Remastered)"),
    ];
    albums_before_box_sets(&mut albums);
    let names: Vec<&str> = albums.iter().map(|album| album.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Metallica (Remastered)",
            "Metallica (Remastered Deluxe Box Set)",
            "Metallica (Live)",
            "Master Of Puppets",
        ]
    );
}

// ---------- the stash ----------

fn found(account: &str, stash: Stash) -> crate::stash::Found<Stash> {
    crate::stash::Found {
        account: account.to_owned(),
        stash,
        age: Duration::ZERO,
        bytes: 0,
        took: Duration::ZERO,
    }
}

#[tokio::test]
async fn what_was_read_comes_back_in_the_next_run() {
    let (first, _) = app();
    first.keep(list_key("liked", ""), songs("ab"));
    first.keep(list_key("playlist", "mix"), songs("abcd"));
    first.keep(list_key("search", "words"), songs("x"));
    let json = serde_json::to_string(&first.stash()).unwrap();

    let (next, _) = app();
    next.unstash(found("me", serde_json::from_str(&json).unwrap()));
    let mix = next.unshelve("playlist", "mix").unwrap();
    assert!(same_tracks(&mix, &songs("abcd")));
    assert!(next.unshelve("search", "words").is_none(), "no searches");
    assert!(locked(&next.saved).contains("b"), "the hearts are there");
}

#[test]
fn another_accounts_stash_is_left_alone() {
    let (app, _) = app();
    let stash = Stash {
        lists: vec![(list_key("liked", ""), Arc::new(songs("ab")))],
        ..Stash::default()
    };
    app.unstash(found("somebody else", stash));
    assert!(app.unshelve("liked", "").is_none());
    assert!(locked(&app.saved).is_empty());
}

// ---------- the API ----------

/// Serves the API on a port of its own, and answers its address.
async fn served(app: Arc<App>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let router = routes(app, crate::guard::Token::of("letmein"));
    tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
    });
    address
}

#[tokio::test]
async fn plays_a_playlist_over_http_only_for_those_let_in() {
    let (app, deck) = app();
    let address = served(app.clone()).await;
    let http = reqwest_client();
    let play = format!("{address}/api/play?kind=playlist&id=mix&index=0&track=c");

    let refused = http.post(&play).send().await.unwrap();
    assert_eq!(refused.status().as_u16(), 401);
    assert_eq!(asked(&deck), Vec::<String>::new());

    let played = http
        .post(format!("{play}&token=letmein"))
        .send()
        .await
        .unwrap();
    assert_eq!(played.status().as_u16(), 200);
    let status: serde_json::Value = serde_json::from_str(&played.text().await.unwrap()).unwrap();
    assert_eq!(
        status["track"]["id"], "c",
        "the song picked, wherever it is by now"
    );
    assert_eq!(
        (status["index"].as_u64(), status["queue_len"].as_u64()),
        (Some(2), Some(4))
    );
    assert_eq!(asked(&deck), ["load c"]);

    let missing = http
        .post(format!(
            "{address}/api/play?kind=playlist&id=other&token=letmein"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status().as_u16(), 500);
    assert_eq!(now(&app), "c", "what plays goes on");
}
