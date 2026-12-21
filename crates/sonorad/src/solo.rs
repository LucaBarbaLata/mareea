//! `sonorad soloist <status | fetch | pair | on | off>`: setting up Spotify's Soloist, the player
//! that plays lossless, on the TV.
//!
//! Soloist is armhf and needs glibc 2.38; the TV is armel with glibc 2.28, so sonorad is built with
//! `SONORA_SOLOIST_LOADER` pointing at `soloist/run.sh`, which starts it through its own runtime in
//! the lossless add-on (`lossless.rs`) with PulseAudio's socket and cookie. Once it is set up and on, the Spotify provider
//! plays through it instead of librespot, from the next start of `sonorad serve`.

use anyhow::{Result, bail};
use tokio::sync::oneshot;

pub async fn run(what: Option<&str>) -> Result<()> {
    match what.unwrap_or("status") {
        "status" => {
            status();
            Ok(())
        }
        "fetch" => {
            runtime().await?;
            let build = soloist::fetch().await?;
            println!("soloist {} is installed", build.version);
            Ok(())
        }
        "pair" => pair().await,
        "on" | "off" => {
            soloist::enable(what == Some("on"))?;
            status();
            println!("restart sonorad to apply it: killall sonorad");
            Ok(())
        }
        other => bail!("usage: sonorad soloist <status | fetch | pair | on | off> (got `{other}`)"),
    }
}

fn status() {
    let build = soloist::installed()
        .map(|b| b.version)
        .unwrap_or_else(|| "not installed".to_owned());
    println!(
        "soloist: {build}; set up (program, key, paired): {}; on: {}; plays: {}",
        soloist::set_up(),
        soloist::enabled(),
        soloist::ready()
    );
}

/// Fetches what Soloist runs on, unless it is there.
async fn runtime() -> Result<()> {
    if !crate::lossless::runtime_there() {
        println!("fetching the lossless add-on's runtime");
        crate::lossless::install_runtime(|_| {}).await?;
    }
    Ok(())
}

/// Reads the API key from stdin, then waits up to 10 minutes for the device to be picked in one
/// of Spotify's apps. The key is stored only once the pairing went through.
async fn pair() -> Result<()> {
    runtime().await?;
    if soloist::installed().is_none() {
        let build = soloist::fetch().await?;
        println!("soloist {} is installed", build.version);
    }
    eprint!("Paste the Soloist API key, then press Enter: ");
    let mut key = String::new();
    std::io::stdin().read_line(&mut key)?;
    let (listening, port) = oneshot::channel();
    tokio::spawn(async move {
        if let Ok(port) = port.await {
            println!(
                "\nSoloist waits on port {port}: in the Spotify app open the device list and pick \"{}\" (10 minutes).",
                soloist::DEVICE
            );
        }
    });
    match soloist::pair(key, None, listening).await {
        Ok(()) => {
            status();
            println!("paired; restart sonorad to play through Soloist: killall sonorad");
            Ok(())
        }
        Err(trouble) => bail!("pairing did not finish: {trouble:?}"),
    }
}
