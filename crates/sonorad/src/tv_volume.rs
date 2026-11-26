//! The TV's own volume, through webOS's audio service, so Spotify Connect and the UI's slider move
//! the TV (and the remote's volume keys show up on the phone) instead of a software gain.
//!
//! `luna://com.webos.service.audio/master/getVolume {"subscribe":true}` answers with the current
//! level and then once per change; `master/setVolume {"soundOutput", "volume"}` sets it.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::sync::{mpsc, watch};

use crate::luna;

const GET: &str = "luna://com.webos.service.audio/master/getVolume";
const SET: &str = "luna://com.webos.service.audio/master/setVolume";
/// Changes the TV reports this soon after a set of ours are echoes of steps already passed.
const ECHO: Duration = Duration::from_millis(1500);
const RESUBSCRIBE: Duration = Duration::from_secs(5);

/// The TV's volume as the audio service last told it.
#[derive(Clone, Debug)]
struct Known {
    volume: u32,
    max: u32,
    output: String,
    adjustable: bool,
}

impl Known {
    fn ratio(&self) -> f32 {
        self.volume as f32 / self.max.max(1) as f32
    }
}

/// A handle on the TV's volume. Sets are coalesced: only the latest level asked for is sent.
pub struct TvVolume {
    want: watch::Sender<Option<u32>>,
    known: Arc<Mutex<Option<Known>>>,
    last_set: Arc<Mutex<Option<(Instant, u32)>>>,
}

impl TvVolume {
    /// Starts following the TV's volume, or `None` off webOS. The receiver gets the level as a
    /// 0..1 ratio on start and whenever it changes on the TV (the remote, another app).
    pub fn start() -> Option<(Self, mpsc::UnboundedReceiver<f32>)> {
        if !luna::available() {
            return None;
        }
        let (want, wanted) = watch::channel(None);
        let (changes, heard) = mpsc::unbounded_channel();
        let volume = Self {
            want,
            known: Arc::new(Mutex::new(None)),
            last_set: Arc::new(Mutex::new(None)),
        };
        tokio::spawn(follow(
            volume.known.clone(),
            volume.last_set.clone(),
            changes,
        ));
        tokio::spawn(apply(volume.known.clone(), wanted));
        Some((volume, heard))
    }

    /// Whether the TV said its volume can be set (it cannot on some fixed-level outputs).
    pub fn adjustable(&self) -> bool {
        lock(&self.known)
            .as_ref()
            .is_none_or(|known| known.adjustable)
    }

    /// Asks for `ratio` (0..1) of the TV's range.
    pub fn set(&self, ratio: f32) {
        let max = lock(&self.known).as_ref().map_or(100, |known| known.max);
        let volume = (ratio.clamp(0.0, 1.0) * max as f32).round() as u32;
        *lock(&self.last_set) = Some((Instant::now(), volume));
        self.want.send_replace(Some(volume));
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps a subscription to the TV's volume open, resubscribing when `luna-send` exits.
async fn follow(
    known: Arc<Mutex<Option<Known>>>,
    last_set: Arc<Mutex<Option<(Instant, u32)>>>,
    changes: mpsc::UnboundedSender<f32>,
) {
    loop {
        match luna::subscribe(GET, r#"{"subscribe":true}"#) {
            Ok(mut child) => {
                if let Some(out) = child.stdout.take() {
                    let mut lines = BufReader::new(out).lines();
                    // after a set of ours, reports that disagree with it wait for the echo window
                    // to close, and then the level the TV ended on is sent once
                    let mut resync: Option<tokio::time::Instant> = None;
                    loop {
                        let line = match resync {
                            Some(at) => tokio::select! {
                                line = lines.next_line() => line,
                                () = tokio::time::sleep_until(at) => {
                                    resync = None;
                                    let level = lock(&known).as_ref().map(Known::ratio);
                                    if let Some(level) = level
                                        && changes.send(level).is_err()
                                    {
                                        return;
                                    }
                                    continue;
                                }
                            },
                            None => lines.next_line().await,
                        };
                        let Ok(Some(line)) = line else {
                            break;
                        };
                        let Some(now) = parse(&line) else {
                            continue;
                        };
                        let set = *lock(&last_set);
                        let level = now.ratio();
                        let echo =
                            set.filter(|(at, volume)| at.elapsed() < ECHO && *volume != now.volume);
                        *lock(&known) = Some(now);
                        if let Some((at, _)) = echo {
                            resync = Some(tokio::time::Instant::from_std(at + ECHO));
                            continue;
                        }
                        if changes.send(level).is_err() {
                            return;
                        }
                    }
                }
                let _ = child.kill().await;
                log::warn!("volume: the TV's volume subscription ended, subscribing again");
            }
            Err(error) => log::warn!("volume: {error:#}"),
        }
        tokio::time::sleep(RESUBSCRIBE).await;
    }
}

/// Sends the latest level asked for, one call at a time.
async fn apply(known: Arc<Mutex<Option<Known>>>, mut wanted: watch::Receiver<Option<u32>>) {
    while wanted.changed().await.is_ok() {
        let Some(volume) = *wanted.borrow_and_update() else {
            continue;
        };
        let output = lock(&known)
            .as_ref()
            .map(|known| known.output.clone())
            .unwrap_or_default();
        let payload = serde_json::json!({ "soundOutput": output, "volume": volume }).to_string();
        match luna::call(SET, &payload).await {
            Ok(()) => log::debug!("volume: TV at {volume}"),
            Err(error) => log::warn!("volume: cannot set the TV's volume: {error:#}"),
        }
    }
}

/// Reads one answer of `master/getVolume`.
fn parse(line: &str) -> Option<Known> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let status = value.get("volumeStatus")?;
    Some(Known {
        volume: status.get("volume")?.as_u64()? as u32,
        max: status
            .get("maxVolume")
            .and_then(Value::as_u64)
            .unwrap_or(100) as u32,
        output: status
            .get("soundOutput")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        adjustable: status
            .get("adjustVolume")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    })
}
