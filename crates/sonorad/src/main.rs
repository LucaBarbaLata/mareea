//! sonorad: Sonora's Spotify backend, headless, for the webOS TV.
//! Step 2: sign in once, probe the catalog, play search results through Sonora's engine.

use std::io::Write as _;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use music::equalizer::{Curve, EqualizerWriter};
use music::{
    Analyzer, Meter, MusicProvider as _, PlaybackConfig, PlaybackEvent, PromptSink,
    ProviderSession, Quality, SignIn, SignInPrompt, Transcode,
};
use spotify::SpotifyProvider;

mod about;
mod guard;
mod lossless;
mod luna;
mod pipe;
mod serve;
mod settings;
mod setup;
mod sheets;
mod solo;
mod stash;
mod tv_volume;
mod update;

/// When the process started, for the startup times `serve` logs.
pub static STARTED: OnceLock<Instant> = OnceLock::new();

fn main() -> Result<()> {
    STARTED.get_or_init(Instant::now);
    // the ALSA route's pacat end runs before anything else starts (see pipe.rs)
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("pacat") => pipe::pacat(&args[1..]),
        Some("unmute") => pipe::unmute(args.get(1).map(String::as_str)),
        _ => run(args),
    }
}

#[tokio::main]
async fn run(args: Vec<String>) -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // reqwest is built without a crypto provider; install ring before any client exists.
    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();

    // the TV: no resampling in Sonora (Spotify is 44.1 kHz) and a large buffer for a slow CPU
    music::output::choose_rate(Some(44_100));
    music::output::choose_buffer(Some(4096));
    let provider = SpotifyProvider::from_env();
    let arg = args.get(1).map(String::as_str);
    match args.first().map(String::as_str).unwrap_or("probe") {
        "login" => login(&provider).await,
        "probe" => probe(&provider, arg).await,
        "play" => play(&provider, arg).await,
        "serve" => {
            lossless::sweep();
            let stashed = serve::read_stash();
            let session = match provider.restore().await {
                Ok(Some(session)) => session,
                Ok(None) => setup::run(&provider, None).await?,
                Err(error) if setup::needed(&error) => {
                    log::warn!("serve: the kept sign-in is no good any more: {error:#}");
                    setup::run(&provider, Some(setup::words(&error))).await?
                }
                Err(error) => return Err(error),
            };
            serve::run(session, stashed).await
        }
        "soloist" => solo::run(arg).await,
        "update" => {
            match update::look().await? {
                Some(newer) => println!("Mareea {} is out", newer.version),
                None => println!("Mareea {} is the newest", env!("CARGO_PKG_VERSION")),
            }
            Ok(())
        }
        "artist" => artist(&provider, arg).await,
        "lyrics" => {
            let api = restore(&provider).await?.api;
            let sources = serve::lyric_sources();
            sheets::run(api, sources, &serve::LYRICS_PRIORITY, &args[1..]).await
        }
        other => bail!(
            "usage: sonorad <login | probe [query] | play [query] | serve | artist <name> | lyrics [songs | track id...] | soloist [status | fetch | pair | on | off] | update> (got `{other}`)"
        ),
    }
}

async fn login(provider: &SpotifyProvider) -> Result<()> {
    let prompt: PromptSink = Arc::new(|prompt: SignInPrompt| match prompt {
        SignInPrompt::Url(url) | SignInPrompt::Window(url) => println!(
            "\n1) Open on your PC:\n{url}\n\n\
             2) After login the browser lands on http://127.0.0.1:8989/login?code=... (page fails, that's ok).\n   Copy that full URL.\n\
             3) In a second SSH session on the TV run:  curl \"<that URL>\"\n"
        ),
        SignInPrompt::Code { code, url } => println!("open {url} and enter code {code}"),
        other => println!("sign-in prompt: {other:?}"),
    });
    let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let session = provider.sign_in(SignIn::Default, prompt, rx).await?;
    println!(
        "OK: signed in as {} ({})",
        session.profile.display_name, session.profile.id
    );
    Ok(())
}

async fn restore(provider: &SpotifyProvider) -> Result<ProviderSession> {
    let session = provider
        .restore()
        .await?
        .context("no stored credentials, run `sonorad login` first")?;
    println!(
        "user: {} ({})",
        session.profile.display_name, session.profile.id
    );
    Ok(session)
}

async fn probe(provider: &SpotifyProvider, query: Option<&str>) -> Result<()> {
    let session = restore(provider).await?;
    let api = session.api.clone();

    match api.playlists().await {
        Ok(playlists) => {
            println!("playlists: {}", playlists.len());
            for playlist in playlists.iter().take(5) {
                println!("  - {} ({} tracks)", playlist.name, playlist.track_count);
            }
        }
        Err(error) => println!("playlists: ERROR {error:#}"),
    }

    match api.home().await {
        Ok(home) => {
            println!("home sections: {}", home.sections.len());
            for section in home.sections.iter().take(6) {
                println!("  - {} ({} items)", section.title, section.items.len());
            }
        }
        Err(error) => println!("home: ERROR {error:#}"),
    }

    let query = query.unwrap_or("In Flames");
    match api.search(query).await {
        Ok(tracks) => {
            println!("search `{query}`: {} tracks", tracks.len());
            for track in tracks.iter().take(5) {
                println!("  - {} / {}", track.name, track.artists);
            }
        }
        Err(error) => println!("search: ERROR {error:#}"),
    }
    Ok(())
}

/// Prints the albums of the artist `name` finds, as Spotify lists the popular ones, as the artist page
/// orders them with that list, and without it.
async fn artist(provider: &SpotifyProvider, name: Option<&str>) -> Result<()> {
    let api = restore(provider).await?.api;
    let name = name.context("which artist?")?;
    let found = api.search_artists(name).await?;
    let found = found.first().context("no such artist")?;
    let known = vec![music::Track::default(); 30];
    let (facts, catalogue, songs) = tokio::join!(
        api.artist_facts(&found.id),
        api.artist_catalogue(&found.id, &known),
        api.artist_tracks(&found.id)
    );
    let (popular, releases, songs) = (facts?.popular, catalogue?.albums, songs?);
    println!("{} ({} releases)", found.name, releases.len());
    let show = |what: &str, albums: &[music::Album]| {
        println!("  {what}:");
        for album in albums.iter().take(10) {
            println!("    {} {:?} {}", album.year, album.release_type, album.name);
        }
    };
    show("Spotify's popular releases", &popular);
    let page = serve::popular_albums(releases.clone(), &popular, &songs);
    show("the page", &page);
    show("before", &serve::popular_albums(releases, &[], &songs));
    Ok(())
}

/// Plays the first five playable search results one after another, on the default output
/// (PulseAudio when PULSE_SERVER points at the TV's socket).
async fn play(provider: &SpotifyProvider, query: Option<&str>) -> Result<()> {
    let session = restore(provider).await?;
    let query = query.unwrap_or("In Flames");
    let queue: Vec<(String, String)> = session
        .api
        .search(query)
        .await?
        .into_iter()
        .filter(|track| track.playable)
        .filter_map(|track| {
            let label = format!("{} / {}", track.name, track.artists);
            track.id.map(|id| (id, label))
        })
        .take(5)
        .collect();
    if queue.is_empty() {
        bail!("nothing playable for `{query}`");
    }

    let config = PlaybackConfig {
        normalisation: false,
        gapless: true,
        position_interval: Duration::from_secs(1),
        gain: 1.0,
        equalizer: EqualizerWriter::new(false, Curve::bands(&[])).reader(),
        transcode: Transcode::default(),
        quality: Quality::High,
        meter: Meter::default(),
        analyzer: Analyzer::default(),
        vault: None,
    };
    let (player, mut events) = session.playback.start(config);

    let mut index = 0;
    println!("[1/{}] {}", queue.len(), queue[0].1);
    player.load(&queue[0].0, Duration::ZERO, false)?;

    while let Some(event) = events.next().await {
        match event {
            PlaybackEvent::Position { at, .. } => {
                print!("\r  {:>3}:{:02}", at.as_secs() / 60, at.as_secs() % 60);
                std::io::stdout().flush().ok();
            }
            PlaybackEvent::Ended { .. } | PlaybackEvent::Unavailable { .. } => {
                if let PlaybackEvent::Unavailable { .. } = event {
                    println!("\n  unavailable, skipping");
                }
                index += 1;
                let Some((id, label)) = queue.get(index) else {
                    println!("\nqueue done");
                    break;
                };
                println!("\n[{}/{}] {label}", index + 1, queue.len());
                player.load(id, Duration::ZERO, false)?;
            }
            other => println!("\n  event: {other:?}"),
        }
    }
    Ok(())
}
