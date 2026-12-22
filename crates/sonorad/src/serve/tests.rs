//! The queue, the sleep timer, the volume's limits, the stash and the API, on a made-up Spotify and a
//! player that only notes what it is asked.

use music::{Album, PlaybackEvent};

use super::api::routes;
use super::dto::albums_before_box_sets;
use super::library::Saves;
use super::lists::{list_key, newest_first, same_tracks};
use super::shop::{Asked, Deck, Shop, picture, song, songs};
use super::warm::Stash;
use super::*;

fn app() -> (Arc<App>, Asked) {
    app_of(Arc::new(Shop::default()))
}

/// The app on a made-up Spotify the test keeps hold of.
fn app_of(shop: Arc<Shop>) -> (Arc<App>, Asked) {
    // as main does, before anything makes an HTTP client; the second time it says it is there already
    let _ = rustls::crypto::ring::default_provider().install_default();
    let asked = Asked::default();
    let app = App::new(
        MeDto {
            id: "me".to_owned(),
            name: "Me".to_owned(),
        },
        shop,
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

/// The app on Soloist, playing an artist's songs, of which Spotify knows no collection.
fn on_soloist(letters: &str) -> (Arc<App>, Asked) {
    let (app, asked) = playing(letters);
    let mut app = Arc::into_inner(app).expect("nothing else holds the app yet");
    app.soloist = true;
    (Arc::new(app), asked)
}

/// Soloist lists what comes after the current song: its own queue, then what it picked itself.
async fn lists(app: &Arc<App>, queued: &str, upcoming: &str) {
    let ids = |letters: &str| letters.chars().map(String::from).collect();
    app.follow_order(soloist::Order::Listing {
        track: now(app),
        queued: ids(queued),
        upcoming: ids(upcoming),
    })
    .await;
}

#[tokio::test]
async fn what_waits_on_soloists_queue_comes_before_an_artists_songs() {
    let (app, _) = on_soloist("abcd");
    // what Soloist picks itself is no order for these songs
    lists(&app, "xy", "dq").await;
    assert_eq!(queue(&app), "axybcd");
    assert_eq!(app.status().next.map(|t| t.id).as_deref(), Some("x"));
    lists(&app, "xy", "dq").await;
    assert_eq!(queue(&app), "axybcd", "the same list changes nothing");
    over(&app);
    assert_eq!(now(&app), "x");
    lists(&app, "y", "").await;
    assert_eq!(queue(&app), "axybcd");
    lists(&app, "", "").await;
    assert_eq!(queue(&app), "axbcd", "taken off on the phone");
}

#[tokio::test]
async fn the_next_song_put_on_soloists_queue_stays_where_it_is() {
    let (app, _) = on_soloist("abcd");
    lists(&app, "b", "").await;
    assert_eq!(queue(&app), "abcd");
    over(&app);
    lists(&app, "", "").await;
    assert_eq!((queue(&app).as_str(), now(&app).as_str()), ("abcd", "b"));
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

#[tokio::test]
async fn what_was_listened_to_is_listed_and_plays_from_there() {
    let (app, _) = playing("abcd");
    let listen = |app: &Arc<App>, secs: std::ops::RangeInclusive<u64>| {
        for at in secs.map(Duration::from_secs) {
            let id = app.status().track.map(|track| track.id);
            app.on_event(PlaybackEvent::Position { id, at });
        }
    };
    let recent = |app: &App| -> String {
        let songs = app.recent();
        songs.iter().filter_map(|song| song.id.clone()).collect()
    };
    let mut told = app.tx.subscribe();
    listen(&app, 1..=20);
    assert_eq!(recent(&app), "", "not yet");
    listen(&app, 21..=40);
    assert_eq!(recent(&app), "a");
    let mut news = 0;
    while let Ok(said) = told.try_recv() {
        news += usize::from(said == r#"{"list":"recent"}"#);
    }
    assert_eq!(news, 1, "the UIs hear of it once");

    over(&app); // b, skipped after 5 s
    listen(&app, 1..=5);
    over(&app);
    listen(&app, 1..=40);
    assert_eq!(recent(&app), "ca");

    // the third run on, played from the list: `a` is heard again, and is there only once
    let json = serde_json::to_string(&app.stash()).unwrap();
    let (next, _) = self::app();
    next.unstash(found("me", serde_json::from_str(&json).unwrap()));
    assert_eq!(recent(&next), "ca");
    let address = served(next.clone()).await;
    let (status, _) = ask(&address, true, "play?kind=recent&index=1&track=a").await;
    let plays = next.status().track.map(|track| track.id);
    assert_eq!((status, plays.as_deref()), (200, Some("a")));
    listen(&next, 1..=40);
    assert_eq!(recent(&next), "ac");
}

#[tokio::test]
async fn home_is_the_last_runs_at_first_and_says_when_it_changed() {
    let (first, _) = app();
    let fresh = first.read_home().await.unwrap();
    let (second, _) = app();
    *locked(&second.stashed_home) = Some(Arc::new(fresh[1..].to_vec()));
    let mut told = second.tx.subscribe();
    assert_eq!(second.home().await.unwrap().len(), fresh.len() - 1);
    let news = tokio::time::timeout(Duration::from_secs(5), told.recv()).await;
    assert_eq!(news.unwrap().unwrap(), r#"{"list":"home"}"#);
    assert_eq!(second.home().await.unwrap().len(), fresh.len());
    second.read_home().await.unwrap();
    assert!(told.try_recv().is_err(), "the same again is no news");
}

#[tokio::test]
async fn new_releases_get_a_row_on_home_and_are_looked_for_once_a_day() {
    let shop = Arc::new(Shop::default());
    let (app, _) = app_of(shop.clone());
    let address = served(app.clone()).await;
    let titles = async || -> Vec<String> {
        let (_, text) = ask(&address, false, "home").await;
        let rows: serde_json::Value = serde_json::from_str(&text).unwrap();
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| row["title"].as_str().unwrap().to_owned())
            .collect()
    };
    let before = titles().await;
    let mut told = app.tx.subscribe();
    let home_news = |told: &mut tokio::sync::broadcast::Receiver<String>| {
        let mut news = 0;
        while let Ok(said) = told.try_recv() {
            news += usize::from(said == r#"{"list":"home"}"#);
        }
        news
    };
    app.look_for_releases(Duration::ZERO).await.unwrap();
    let after = titles().await;
    assert_eq!(after[1], "New from artists you follow");
    assert_eq!((after.len(), home_news(&mut told)), (before.len() + 1, 1));
    // followed are ar1 and ar3, with one from 9 and one from 27 days ago
    let row = serde_json::to_value(app.new_releases()).unwrap();
    let ids: Vec<&str> = row["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["al1", "al3"]);

    // the next run has them at once, and does not ask again the same day
    let json = serde_json::to_string(&app.stash()).unwrap();
    let (next, _) = app_of(shop);
    next.unstash(found("me", serde_json::from_str(&json).unwrap()));
    let mut told = next.tx.subscribe();
    assert_eq!(serde_json::to_value(next.new_releases()).unwrap(), row);
    let kept = locked(&next.releases).clone();
    next.look_for_releases(Duration::ZERO).await.unwrap();
    assert!(
        Arc::ptr_eq(&kept, &locked(&next.releases)),
        "nobody was asked"
    );
    assert_eq!(home_news(&mut told), 0);

    // following one more is a reason to ask before the day is over
    next.api.set_artist_saved("ar2", true).await.unwrap();
    next.read_saved(Saves::Artists).await.unwrap();
    next.look_for_releases(Duration::ZERO).await.unwrap();
    let row = serde_json::to_string(&next.new_releases()).unwrap();
    assert!(row.contains("al2"), "{row}");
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

/// Serves the UI on made-up music for a browser until it is stopped, so a page can be looked at and
/// driven without an account or a TV: http://127.0.0.1:8970/?tv&token=letmein (`MADE_UP_PORT` for another).
///
///     python3 tools/join_ui.py && cargo test -p sonorad -- --ignored on_made_up_music
#[tokio::test]
#[ignore = "runs until it is stopped"]
async fn on_made_up_music() {
    let (app, deck) = app();
    let port = std::env::var("MADE_UP_PORT").unwrap_or_else(|_| "8970".to_owned());
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    let svg = |axum::extract::Path(name): axum::extract::Path<String>| async move {
        let kind = [(axum::http::header::CONTENT_TYPE, "image/svg+xml")];
        (kind, picture(&name))
    };
    let router = routes(app.clone(), crate::guard::Token::of("letmein"))
        .route("/made-up/{name}", axum::routing::get(svg));
    let liked = app.api.saved_tracks().await.unwrap();
    *locked(&app.saved) = liked.into_iter().filter_map(|t| t.id).collect();
    tokio::spawn(app.clone().keep_up());
    let new_after = std::env::var("MADE_UP_NEW_AFTER")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .unwrap_or(4);
    tokio::spawn(
        app.clone()
            .watch_releases(Duration::from_secs(new_after), Duration::from_millis(100)),
    );
    tokio::spawn(async move {
        // what a player would say: a load plays at once, and the clock runs while it plays
        let (mut at, mut on) = (Duration::ZERO, false);
        let beat = Duration::from_millis(200);
        loop {
            tokio::time::sleep(beat).await;
            for what in asked(&deck) {
                match what.split_once(' ') {
                    Some(("load", _)) => (at, on) = (Duration::ZERO, true),
                    Some(("hold", _)) => (at, on) = (Duration::ZERO, false),
                    Some((_, ms)) => at = Duration::from_millis(ms.parse().unwrap()),
                    None => on = what == "play",
                }
                let id = app.status().track.map(|track| track.id);
                app.on_event(match on {
                    true => PlaybackEvent::Playing { id, at },
                    false => PlaybackEvent::Paused { id, at },
                });
            }
            let playing = app.status();
            if on && playing.track.is_some() {
                at += beat;
                match at.as_millis() as u64 > playing.duration_ms {
                    true => over(&app),
                    false if at.as_millis().is_multiple_of(1000) => {
                        let id = playing.track.map(|track| track.id);
                        app.on_event(PlaybackEvent::Position { id, at });
                    }
                    false => {}
                }
            }
        }
    });
    println!("http://127.0.0.1:{port}/?tv&token=letmein");
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await
    .unwrap();
}

/// Asks a server started with `served`, and gives the answer's status and text.
async fn ask(address: &str, post: bool, path: &str) -> (u16, String) {
    let http = reqwest_client();
    let joint = if path.contains('?') { '&' } else { '?' };
    let url = format!("{address}/api/{path}{joint}token=letmein");
    let request = match post {
        true => http.post(url),
        false => http.get(url),
    };
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

#[tokio::test]
async fn renames_the_listeners_playlists_and_takes_out_only_those_of_others() {
    let (app, _) = app();
    let address = served(app.clone()).await;
    let named = async |id: &str| {
        let lists = app.library().await.unwrap();
        lists.iter().find(|p| p.id == id).map(|p| p.name.clone())
    };

    let (status, _) = ask(
        &address,
        true,
        "playlist/rename?id=gym&name=%20Leg%20day%20",
    )
    .await;
    assert_eq!(
        (status, named("gym").await.as_deref()),
        (200, Some("Leg day"))
    );
    let (status, why) = ask(&address, true, "playlist/rename?id=rain&name=Mine").await;
    assert_eq!(
        (status, why.as_str()),
        (500, "Only your own playlists can be renamed")
    );

    let (status, _) = ask(&address, true, "playlist/save?id=gym&saved=false").await;
    assert_eq!(status, 500, "taking it out would delete it");
    assert!(named("gym").await.is_some());
    ask(&address, true, "playlist/save?id=rain&saved=false").await;
    assert!(named("rain").await.is_none());
}

#[tokio::test]
async fn the_queue_becomes_a_playlist_from_the_song_that_plays_on() {
    let (app, _) = playing("abcbd");
    let address = served(app.clone()).await;
    over(&app); // b plays
    let (status, _) = ask(&address, true, "queue/save?name=%20Tonight%20").await;
    assert_eq!(status, 200);
    let lists = app.api.playlists().await.unwrap();
    let made = lists.iter().find(|list| list.name == "Tonight").unwrap();
    let songs = app.api.playlist_tracks(&made.id).await.unwrap();
    let ids: Vec<String> = songs.into_iter().filter_map(|song| song.id).collect();
    assert_eq!(ids.concat(), "bcd", "each once, without the one before");

    let (_, why) = ask(&address, true, "queue/save?name=%20").await;
    assert_eq!(why, "The playlist needs a name");
    let (idle, _) = self::app();
    let address = served(idle).await;
    let (_, why) = ask(&address, true, "queue/save?name=Nothing").await;
    assert_eq!(why, "There is nothing in the queue");
}

#[tokio::test]
async fn moves_a_song_within_a_playlist_and_refuses_when_it_is_not_what_was_shown() {
    let (app, _) = app();
    let address = served(app.clone()).await;
    let listed = async || -> Vec<String> {
        let songs = app.api.playlist_tracks("gym").await.unwrap();
        songs.into_iter().filter_map(|song| song.id).collect()
    };
    let before = listed().await;
    let shown = app.list("playlist", "gym").await.unwrap();
    assert_eq!(shown.len(), before.len());
    let ask_move = |id: &str, from: usize, to: usize| {
        format!("playlist/move?playlist=gym&id={id}&from={from}&to={to}")
    };

    let (status, _) = ask(&address, true, &ask_move(&before[2], 2, 5)).await;
    assert_eq!(status, 200);
    let mut wanted = before.clone();
    let song = wanted.remove(2);
    wanted.insert(5, song);
    assert_eq!(listed().await, wanted);
    let kept = app.list("playlist", "gym").await.unwrap();
    assert_eq!(
        kept[5].id.as_ref(),
        Some(&before[2]),
        "the page's next answer"
    );

    // back up, to the very top
    let (status, _) = ask(&address, true, &ask_move(&before[2], 5, 0)).await;
    assert_eq!((status, &listed().await[0]), (200, &before[2]));

    // another song is there by now, or the place does not exist
    let order = listed().await;
    for wrong in [
        ask_move(&before[9], 0, 3),
        ask_move(&order[0], 0, order.len()),
    ] {
        let (status, why) = ask(&address, true, &wrong).await;
        assert_eq!(status, 500);
        assert!(why.starts_with("This playlist has changed"), "{why}");
    }
    // changed on the phone since the page was drawn
    app.api
        .remove_track_from_playlist("gym", &order[7])
        .await
        .unwrap();
    let (status, _) = ask(&address, true, &ask_move(&order[0], 0, 3)).await;
    assert_eq!(status, 500);
    assert_eq!(listed().await[0], order[0], "nothing moved");
}

#[test]
fn a_moved_song_goes_past_the_ones_that_do_not_play() {
    let song = |id: &str| Track {
        id: Some(id.trim_end_matches('-').to_owned()),
        playable: !id.ends_with('-'),
        ..Track::default()
    };
    let moved = |from, to| {
        let mut songs: Vec<Track> = ["a", "b-", "c", "d", "e-", "f"].map(song).to_vec();
        let done = super::pages::move_listed(&mut songs, from, to);
        let ids: Vec<String> = songs.into_iter().filter_map(|song| song.id).collect();
        done.then(|| ids.concat())
    };
    // listed are a, c, d, f
    assert_eq!(moved(0, 1).as_deref(), Some("bcadef"));
    assert_eq!(moved(3, 0).as_deref(), Some("fabcde"));
    assert_eq!(moved(1, 3).as_deref(), Some("abdefc"));
    assert_eq!(moved(2, 2).as_deref(), Some("abcdef"));
    assert_eq!(moved(0, 4), None);
}

#[tokio::test]
async fn pins_what_spotify_lets_it_and_says_where_everything_stands() {
    let (app, _) = app();
    let address = served(app.clone()).await;
    let stands = async |id: &str| {
        let lists = app.read_library().await.unwrap();
        lists.iter().find(|p| p.id == id).unwrap().mark
    };
    assert_eq!(
        (stands("gym").await.pinned, stands("april").await.recent),
        (false, Some(0))
    );

    let pin = |kind: &str, id: &str| format!("pin?kind={kind}&id={id}&pinned=true");
    for (kind, id) in [
        ("playlist", "gym"),
        ("playlist", "mix"),
        ("album", "al7"),
        ("artist", "ar3"),
    ] {
        assert_eq!(ask(&address, true, &pin(kind, id)).await.0, 200);
    }
    let kept = app.library().await.unwrap();
    assert!(
        kept.iter().find(|p| p.id == "gym").unwrap().mark.pinned,
        "at once"
    );
    let (status, why) = ask(&address, true, &pin("playlist", "rain")).await;
    assert_eq!(status, 500);
    assert!(why.contains("no more pins"), "{why}");
    assert_eq!(ask(&address, true, &pin("track", "s1")).await.0, 500);

    locked(&app.library).take();
    app.marks.lock().await.0 = None;
    assert!(stands("gym").await.pinned && !stands("rain").await.pinned);
    let albums = app.read_saved(super::library::Saves::Albums).await.unwrap();
    assert!(albums.iter().find(|a| a.id == "al7").unwrap().mark.pinned);
}

/// Seen on the TV: a read of the library that was under way as something was pinned came in after it, and
/// the pin went away again.
#[tokio::test]
async fn a_read_from_before_a_change_does_not_take_it_back() {
    let shop = Arc::new(Shop::default());
    let (app, _) = app_of(shop.clone());
    let shown = app.read_library().await.unwrap();
    app.read_saved(super::library::Saves::Albums).await.unwrap();
    app.marks.lock().await.0 = None;
    *locked(&shop.delay) = Duration::from_millis(80);

    let (lists, albums) = (app.clone(), app.clone());
    let under_way = tokio::spawn(async move { lists.library_again(shown).await });
    let and_albums =
        tokio::spawn(async move { albums.read_saved(super::library::Saves::Albums).await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    app.pin("playlist", "gym", true).await.unwrap();
    app.pin("album", "al7", true).await.unwrap();
    under_way.await.unwrap();
    and_albums.await.unwrap().unwrap();

    let gym =
        |list: &[super::dto::PlaylistDto]| list.iter().any(|p| p.id == "gym" && p.mark.pinned);
    let al7 = |list: &[super::dto::SavedDto]| list.iter().any(|a| a.id == "al7" && a.mark.pinned);
    assert!(gym(&app.library().await.unwrap()));
    assert!(al7(&app
        .saved(super::library::Saves::Albums)
        .await
        .unwrap()));
    // and what was read before it is not taken for news by the next read
    assert!(gym(&app.read_library().await.unwrap()));
}

#[tokio::test]
async fn a_page_leads_on_to_other_albums_and_to_who_made_a_playlist() {
    let (app, _) = app();
    let address = served(app).await;
    let json = async |path: &str| -> serde_json::Value {
        let (status, text) = ask(&address, false, path).await;
        assert_eq!(status, 200, "{path}: {text}");
        serde_json::from_str(&text).unwrap()
    };

    let more = json("album/al6/more").await;
    assert_eq!(more["artist"], "Paper Lanterns");
    let kinds: Vec<&str> = more["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|album| album["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["album", "ep", "single", "single", "single"],
        "not the album itself"
    );

    for path in ["user/olga", "user/playlist:found2"] {
        let user = json(path).await;
        assert_eq!(
            (&user["name"], &user["playlists"][0]["id"]),
            (&"Olga".into(), &"rain".into())
        );
    }

    let artist = json("artist/ar1").await;
    let len = |what: &str| artist[what].as_array().unwrap().len();
    assert_eq!((len("top"), len("albums"), len("singles")), (5, 3, 3));
    let similar = artist["similar"].as_array().unwrap();
    assert!(similar.len() > 3 && similar.iter().all(|other| other["id"] != "ar1"));
    assert_ne!(
        artist["appears_on"][0]["artists"],
        artist["albums"][0]["artists"]
    );
    assert!(artist["top"][0]["plays"].as_u64() > artist["top"][1]["plays"].as_u64());
}

#[tokio::test]
async fn a_search_goes_on_page_by_page_without_repeating() {
    let (app, _) = app();
    let address = served(app.clone()).await;
    let count = async |path: &str, kind: &str| {
        let (status, text) = ask(&address, false, path).await;
        assert_eq!(status, 200, "{path}: {text}");
        let found: serde_json::Value = serde_json::from_str(&text).unwrap();
        found[kind].as_array().unwrap().len()
    };
    let more = |kind: &str, page: usize| format!("search?q=salt&kind={kind}&page={page}");

    assert_eq!(count("search?q=salt", "tracks").await, 20);
    assert_eq!(
        count(&more("tracks", 1), "tracks").await,
        20,
        "one of the 21 was there"
    );
    assert_eq!(count(&more("tracks", 9), "tracks").await, 0);
    assert_eq!(count(&more("albums", 2), "albums").await, 20);
    assert_eq!(ask(&address, false, &more("cooks", 1)).await.0, 500);

    // and the queue a song of the second page starts is all of them
    let list = app.list("search", "salt").await.unwrap();
    let played = format!(
        "play?kind=search&q=salt&index=25&track={}",
        list[25].id.as_deref().unwrap()
    );
    assert_eq!(ask(&address, true, &played).await.0, 200);
    let status = app.status();
    assert_eq!((status.index, status.queue_len), (25, 40));
}
