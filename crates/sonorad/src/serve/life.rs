//! sonorad's life with the app: it stays while Mareea is on screen and ends with it.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::Result;
use music::connect::Request;

use super::{APP, App, SCREEN_SAVER_APP};

/// How often it is looked at whether Soloist's cached songs can be brought back to their limit, which
/// it goes past by itself (`keep_cache_small`).
const TRIM_LOOK: Duration = Duration::from_secs(30);
/// How long nothing has to have played on the TV for that. It is done at the end in any case.
const TRIM_QUIET: Duration = Duration::from_secs(5 * 60);
/// Past how many megabytes it is done while the TV plays too: the partition has 1.5 GB for them.
const TRIM_FULL_MB: u64 = 1024;
/// How long the end waits for the last stash to be written, beside `QUIT_FLUSH`.
const STASH_WAIT: Duration = Duration::from_secs(3);
/// How long the app may be off the screen before the music stops and sonorad ends: long enough
/// for the application manager to name what came in front.
const LEAVE_GRACE: Duration = Duration::from_secs(2);
/// How often it is looked at again while the screen saver is over the app.
const COVERED_LOOK: Duration = Duration::from_secs(5);
/// How long a starting sonorad waits for the app's page to connect, and how long it goes on once
/// none is connected (the app crashed, or was closed without a word), before it ends.
const FIRST_CONNECT: Duration = Duration::from_secs(60);
const ALONE_AFTER: Duration = Duration::from_secs(20);
const ALONE_LOOK: Duration = Duration::from_secs(5);
/// How long the pause and the leave from the device list get to go out before sonorad ends.
const QUIT_FLUSH: Duration = Duration::from_millis(1200);
/// What sonorad ends with to be started again at once (`bin/start.sh`).
const RESTART: i32 = 3;
/// Says that this sonorad is ending, for `bin/start.sh`: a launch now waits for that and starts another.
const ENDING: &str = "/tmp/mareea.run/ending";
/// How long trimming Soloist's cached songs may hold up the end.
const QUIT_TRIM: Duration = Duration::from_secs(5);

impl App {
    /// Brings Soloist's cached songs back to their limit once nothing has played on the TV for a
    /// while, once for each time it goes quiet, and at the end (`quit`). While the TV plays they are
    /// left alone up to `TRIM_FULL_MB`. What another device plays does not
    /// count: it is not in that cache.
    pub(super) async fn keep_cache_small(self: Arc<Self>) {
        let trim = |over| tokio::task::spawn_blocking(move || soloist::trim_cache(over));
        let mut quiet: Option<Instant> = None;
        let mut trimmed = false;
        loop {
            tokio::time::sleep(TRIM_LOOK).await;
            let playing = matches!(self.lock().status.state, "playing" | "loading");
            if playing {
                quiet = None;
                trimmed = false;
                trim(TRIM_FULL_MB).await.ok();
                continue;
            }
            let since = *quiet.get_or_insert_with(Instant::now);
            if !trimmed && since.elapsed() >= TRIM_QUIET {
                trimmed = true;
                trim(0).await.ok();
            }
        }
    }

    /// Mareea came on screen or left it. Left for `LEAVE_GRACE`, the music stops and
    /// sonorad ends (`quit`): nothing of the app goes on once it is gone. The
    /// screen saver over it is not a leave, so the music goes on under it until another app comes.
    pub(super) fn ui_seen(self: &Arc<Self>, shown: bool) {
        let turn = self.ui_turn.fetch_add(1, Ordering::AcqRel) + 1;
        self.ui_away.store(!shown, Ordering::Release);
        self.ui_covered.store(false, Ordering::Release);
        if shown {
            log::info!("ui: Mareea is on screen");
            return;
        }
        log::info!("ui: Mareea left the screen");
        let app = self.clone();
        tokio::spawn(async move {
            let mut wait = LEAVE_GRACE;
            let front = loop {
                tokio::time::sleep(wait).await;
                if app.ui_turn.load(Ordering::Acquire) != turn {
                    return;
                }
                let front = front_app().await.unwrap_or_default();
                if front == APP {
                    return log::info!("ui: Mareea is in front again");
                }
                if front != SCREEN_SAVER_APP {
                    app.ui_covered.store(false, Ordering::Release);
                    break front;
                }
                // looked at again, as another app can come after the screen saver
                if !app.ui_covered.swap(true, Ordering::AcqRel) {
                    log::info!("ui: the screen saver is over Mareea, the music goes on");
                }
                wait = COVERED_LOOK;
            };
            let front = match front.is_empty() {
                true => "nothing".to_owned(),
                false => front,
            };
            app.quit(&format!("Mareea left the screen for {front}"), true)
                .await;
        });
    }

    /// Ends sonorad once no page of the app has been connected for a while: the app crashed, or
    /// was closed without saying so. A page on another device on the network counts too.
    pub(super) async fn stay_with_app(self: Arc<Self>) {
        let mut alone = Some(Instant::now());
        let mut patience = FIRST_CONNECT;
        loop {
            tokio::time::sleep(ALONE_LOOK).await;
            if self.tx.receiver_count() > 0 {
                alone = None;
                patience = ALONE_AFTER;
                continue;
            }
            let since = *alone.get_or_insert_with(Instant::now);
            if since.elapsed() >= patience {
                return self.quit("no page of Mareea is connected", false).await;
            }
        }
    }

    /// Waits for the TV to be picked for lossless. This device leaves Spotify's list meanwhile, as
    /// Soloist goes by the same name and the wrong one of the two would be picked.
    pub(super) fn pair_lossless(self: &Arc<Self>) -> Result<()> {
        let app = self.clone();
        self.lossless.pair(self.me.id.clone(), move |paired| {
            if paired {
                tokio::spawn(app.restart("lossless is set up"));
            } else {
                app.list_in_connect(true);
            }
        })?;
        self.list_in_connect(false);
        Ok(())
    }

    /// Ends sonorad as `quit` does, but with `RESTART`, on which `bin/start.sh` starts it again at
    /// once with the app still open: for what is only looked at when it starts.
    pub(super) async fn restart(self: Arc<Self>, why: &'static str) {
        if self.quitting.swap(true, Ordering::AcqRel) {
            return;
        }
        log::info!("serve: {why}, starting over");
        self.halt();
        self.list_in_connect(false);
        self.stash_now("before starting over").await;
        tokio::time::sleep(QUIT_FLUSH).await;
        std::process::exit(RESTART);
    }

    /// Stops the music and ends sonorad with the app. `left`: another app came in front, so should
    /// Mareea be there again by the end, it was opened anew.
    async fn quit(self: Arc<Self>, why: &str, left: bool) {
        if self.quitting.swap(true, Ordering::AcqRel) {
            return;
        }
        log::info!("serve: {why}, stopping the music and ending");
        if let Err(error) = std::fs::write(ENDING, "") {
            log::debug!("serve: cannot leave word of the end: {error}");
        }
        self.halt();
        if let Some(link) = &self.link {
            link.send(Request::Enable(false));
        }
        let app = self.clone();
        let stashing = tokio::spawn(async move { app.stash_now("at the end").await });
        tokio::time::sleep(QUIT_FLUSH).await;
        if tokio::time::timeout(STASH_WAIT, stashing).await.is_err() {
            log::warn!("stash: writing it took too long, the next run reads the one before");
        }
        // The next launch then starts sonorad again, where a page kept in the background would not. One
        // that came meanwhile stays: its `bin/start.sh` waits for this end and starts another.
        let alone = self.tx.receiver_count() == 0;
        match left && alone && front_app().await.as_deref() == Some(APP) {
            true => log::info!("serve: Mareea was opened again meanwhile, it stays"),
            false => close_app().await,
        }
        if self.soloist {
            let trim = tokio::task::spawn_blocking(|| soloist::trim_cache(0));
            if tokio::time::timeout(QUIT_TRIM, trim).await.is_err() {
                log::warn!(
                    "serve: trimming Soloist's cached songs took too long, left for next time"
                );
            }
        }
        log::info!("serve: ended");
        std::process::exit(0);
    }
}

/// Whether Mareea is what the TV shows, the screen saver over it included.
pub async fn in_front() -> bool {
    front_app()
        .await
        .is_some_and(|front| front == APP || front == SCREEN_SAVER_APP)
}

/// Closes the app, so its next launch starts sonorad again.
pub async fn close_app() {
    let payload = format!(r#"{{"id":"{APP}"}}"#);
    if let Err(error) = crate::luna::call(CLOSE_APP, &payload).await {
        log::debug!("serve: cannot close Mareea: {error:#}");
    }
}

/// The app in front on the TV, from the application manager.
pub(super) async fn front_app() -> Option<String> {
    let answer = crate::luna::ask(FOREGROUND, "{}").await.ok()?;
    let value: serde_json::Value = serde_json::from_str(answer.trim()).ok()?;
    value.get("appId")?.as_str().map(str::to_owned)
}

const FOREGROUND: &str = "luna://com.webos.applicationManager/getForegroundAppInfo";

pub(super) const POWER_OFF: &str = "luna://com.webos.service.tvpower/power/powerOff";

const CLOSE_APP: &str = "luna://com.webos.applicationManager/closeByAppId";
