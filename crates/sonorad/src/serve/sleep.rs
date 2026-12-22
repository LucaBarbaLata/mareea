//! The sleep timer.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::life::{POWER_OFF, front_app};
use super::{APP, App, Inner, Repeat, SCREEN_SAVER_APP};

/// How long after the song the sleep timer waits for should have ended it is looked at again.
const SONG_OVER: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Serialize)]
pub(super) struct SleepDto {
    /// How long until the timer is up; 0 once it waits for the end of the song.
    pub(super) left_ms: u64,
}

/// The sleep timer: once it is up the song that plays is the last one, and at
/// its end the music stops and the TV is turned off (`fall_asleep`). Night mode has no part in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Sleep {
    /// Waits for this time.
    At(Instant),
    /// Waits for the end of the song, which has been this far in: Soloist repeats a song by itself,
    /// without saying that it ended.
    Song(Duration),
}

impl App {
    /// Sets the sleep timer, or takes it back.
    pub(super) fn set_sleep(self: &Arc<Self>, sleep: Option<Sleep>) {
        let mut inner = self.lock();
        inner.sleep = sleep;
        log::info!("sleep: {sleep:?}");
        self.publish(&inner);
        if sleep.is_some() {
            tokio::spawn(self.clone().watch_sleep(sleep));
        }
    }

    /// Waits for the timer, and then looks after the song it waits for: its end is seen by
    /// `on_event`, unless it was paused, moved to another device or otherwise never came to it.
    async fn watch_sleep(self: Arc<Self>, mut watched: Option<Sleep>) {
        loop {
            let wait = match watched {
                Some(Sleep::At(at)) => at.saturating_duration_since(Instant::now()),
                Some(Sleep::Song(_)) => {
                    let inner = self.lock();
                    let left = inner
                        .status
                        .duration_ms
                        .saturating_sub(inner.status.position_ms);
                    Duration::from_millis(left) + SONG_OVER
                }
                None => return,
            };
            tokio::time::sleep(wait).await;
            let mut inner = self.lock();
            let plays =
                inner.remote.is_none() && matches!(inner.status.state, "playing" | "loading");
            match inner.sleep {
                // another timer, with a watch of its own, or none
                Some(Sleep::At(at)) if watched != Some(Sleep::At(at)) => return,
                None => return,
                Some(Sleep::At(_)) if plays => {
                    log::info!("sleep: the time is up, this song is the last");
                    let at = Duration::from_millis(inner.status.position_ms);
                    inner.sleep = Some(Sleep::Song(at));
                    self.publish(&inner);
                }
                Some(Sleep::At(_)) => return self.fall_asleep(&mut inner),
                // skipped, or taken back in: the one that plays now is the last
                Some(Sleep::Song(_)) if plays => {}
                Some(Sleep::Song(_)) => {
                    log::info!("sleep: the song it waited for stopped, the timer is off");
                    inner.sleep = None;
                    return self.publish(&inner);
                }
            }
            watched = inner.sleep;
        }
    }

    /// The sleep timer's end: what plays here stops, at the start of the song after it, and the TV is
    /// turned off if it is Mareea that is watched. What another device plays goes on.
    pub(super) fn fall_asleep(self: &Arc<Self>, inner: &mut Inner) {
        inner.sleep = None;
        if inner.remote.is_none() && matches!(inner.status.state, "playing" | "loading") {
            let stays = inner.repeat == Repeat::One;
            if !stays {
                inner.index += 1;
                inner.queued = inner.queued.saturating_sub(1);
            }
            if inner.index >= inner.queue.len() {
                inner.index = 0;
                inner.queued = 0;
            }
            // Soloist is in the next song already, and a load of it, paused, stops it there
            if let Err(error) = self.load_at(inner, Duration::ZERO, false) {
                log::warn!("sleep: cannot hold the next song: {error:#}");
                self.player.pause();
            }
        }
        self.publish(inner);
        tokio::spawn(self.clone().turn_off());
    }

    /// Turns the TV off, as the remote does, unless something else than Mareea is on it.
    async fn turn_off(self: Arc<Self>) {
        if !self.settings().sleep_off {
            return log::info!("sleep: the music stopped, the TV is to stay on");
        }
        let front = front_app().await.unwrap_or_default();
        let ours = front == APP
            || (front == SCREEN_SAVER_APP
                && (self.ui_covered.load(Ordering::Acquire)
                    || !self.ui_away.load(Ordering::Acquire)));
        if !ours {
            return log::info!("sleep: the music stopped, the TV stays on ({front} is in front)");
        }
        match crate::luna::call(POWER_OFF, r#"{"reason":"remoteKey"}"#).await {
            Ok(()) => log::info!("sleep: the music stopped, the TV is turned off"),
            Err(error) => log::warn!("sleep: cannot turn the TV off: {error:#}"),
        }
    }
}
