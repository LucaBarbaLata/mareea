//! The lossless add-on: Spotify's Soloist and what it needs to run on the TV. Mareea carries neither,
//! so they take no room until the listener asks for them, and removing them gives all of it back.
//! Three steps, each one waiting for the listener's word: the download (our runtime from the project's
//! `lossless` branch, built by `webos/build_lossless.py`, then Soloist from Spotify), the listener's
//! API key, and picking the TV in the Spotify app. sonorad then starts over to play through it.

use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail, ensure};
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use soloist::Trouble;

/// The runtime's version, as `webos/build_lossless.py` numbers it.
const VERSION: &str = "1";
/// Pinned to a commit, so what is fetched can never change under a built sonorad.
const ARCHIVE: &str = "https://raw.githubusercontent.com/LucaBarbaLata/mareea/658ba16251ecb134d2296ce51a7ec0f40b905b29/mareea-lossless-1.tar.gz";
const ARCHIVE_BYTES: usize = 6_481_620;
const ARCHIVE_SHA256: &str = "a6710ba89bd3a4d0a52352378e35aa4f8c693ad8f3e9e23df9e746153816f4fd";
/// The room asked for before anything is fetched: both downloads unpacked, and songs to keep.
const ROOM_MB: u64 = 150;
const CONNECT_PATIENCE: Duration = Duration::from_secs(15);
const DOWNLOAD_PATIENCE: Duration = Duration::from_secs(10 * 60);
/// The longest an API key may be, so a wrong paste is not handed to Soloist.
const KEY_LIMIT: usize = 512;
/// Names the version in the runtime's folder. Unpacked last, so it also says the rest is whole.
const MARK: &str = "version";
const TAR_BLOCK: usize = 512;

/// Where the setup stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// Nothing under way. `LosslessDto` says what is there.
    #[default]
    Idle,
    /// Our runtime is being fetched.
    Runtime,
    /// Spotify's Soloist is being fetched.
    Program,
    /// The TV waits to be picked in the Spotify app.
    Pairing,
    /// Set up: sonorad starts over to play through it.
    Ready,
    /// sonorad starts over to remove it.
    Removing,
}

/// Where the setup stands, as the UI and the page on the phone get it.
#[derive(Serialize)]
pub struct LosslessDto {
    pub stage: Stage,
    /// Whether the runtime and Soloist are on the TV.
    pub installed: bool,
    /// Whether it is paired and plays.
    pub on: bool,
    /// How much of the runtime has come, in percent.
    pub percent: u8,
    /// Whether an API key was given that no pairing has refused.
    pub key: bool,
    pub trouble: Option<String>,
}

#[derive(Default)]
struct Now {
    stage: Stage,
    percent: u8,
    /// Kept only in memory until a pairing went through; the soloist crate then stores it.
    key: Option<String>,
    trouble: Option<String>,
    /// Whether the program is there, asked once as it takes running it.
    program: Option<bool>,
    task: Option<tokio::task::AbortHandle>,
}

/// The setup under way, one at a time.
#[derive(Default)]
pub struct Lossless(Mutex<Now>);

impl Lossless {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the UI shows. `on`: whether Soloist plays in this run. Blocking the first time, as it
    /// runs the program once.
    pub fn status(&self, on: bool) -> LosslessDto {
        if self.now().program.is_none() {
            let there = on || (runtime_there() && soloist::installed().is_some());
            self.now().program.get_or_insert(there);
        }
        let now = self.now();
        LosslessDto {
            stage: now.stage,
            installed: runtime_there() && now.program == Some(true),
            on,
            percent: now.percent,
            key: now.key.is_some(),
            trouble: now.trouble.clone(),
        }
    }

    pub fn stand(&self, stage: Stage) {
        self.now().stage = stage;
    }

    /// Takes the API key the listener pasted, on the TV or on their phone.
    pub fn take_key(&self, key: &str) -> Result<()> {
        let key = key.trim();
        ensure!(!key.is_empty(), "Paste the API key first");
        ensure!(
            key.len() <= KEY_LIMIT && !key.contains(char::is_whitespace),
            "That does not look like an API key"
        );
        let mut now = self.now();
        now.key = Some(key.to_owned());
        now.trouble = None;
        Ok(())
    }

    /// Runs `work` as the one thing under way, from `stage` on. What goes wrong is kept for the
    /// listener to read, and the stage is idle again. Fails while something else runs.
    fn begin<F>(self: &Arc<Self>, stage: Stage, work: F) -> Result<()>
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        let mut now = self.now();
        ensure!(now.stage == Stage::Idle, "It is still at the last step");
        now.stage = stage;
        now.percent = 0;
        now.trouble = None;
        let lossless = self.clone();
        let task = tokio::spawn(async move {
            if let Err(trouble) = work.await {
                let mut now = lossless.now();
                now.stage = Stage::Idle;
                now.trouble = Some(trouble);
            }
        });
        now.task = Some(task.abort_handle());
        Ok(())
    }

    /// Fetches what is missing. `done` hears once everything is there, with whether Soloist is
    /// paired already, as after an update of the runtime.
    pub fn install(self: &Arc<Self>, done: impl FnOnce(bool) + Send + 'static) -> Result<()> {
        let lossless = self.clone();
        self.begin(Stage::Runtime, async move {
            lossless.fetch().await.map_err(|error| {
                log::warn!("lossless: cannot install it: {error:#}");
                match error.downcast_ref::<NoRoom>() {
                    Some(room) => room.to_string(),
                    None => "The download did not finish. Is the TV online?".to_owned(),
                }
            })?;
            let mut now = lossless.now();
            now.program = Some(true);
            now.stage = Stage::Idle;
            drop(now);
            done(soloist::set_up());
            Ok(())
        })
    }

    async fn fetch(&self) -> Result<()> {
        if !runtime_there() {
            install_runtime(|percent| self.now().percent = percent).await?;
        }
        self.stand(Stage::Program);
        let program = tokio::task::spawn_blocking(soloist::installed).await?;
        if program.is_none_or(|build| build.stale()) {
            soloist::fetch().await?;
        }
        Ok(())
    }

    /// Waits for the TV to be picked in the Spotify app of `account`. `ended` hears whether that
    /// went through; dropped unheard when the pairing is called off.
    pub fn pair(
        self: &Arc<Self>,
        account: String,
        ended: impl FnOnce(bool) + Send + 'static,
    ) -> Result<()> {
        let Some(key) = self.now().key.clone() else {
            bail!("The API key is missing");
        };
        let lossless = self.clone();
        self.begin(Stage::Pairing, async move {
            let (listening, _) = tokio::sync::oneshot::channel();
            let paired = soloist::pair(key, Some(account), listening).await;
            let Err(trouble) = paired else {
                if let Err(error) = tokio::task::spawn_blocking(|| soloist::enable(true)).await {
                    log::warn!("lossless: cannot switch Soloist on: {error}");
                }
                lossless.stand(Stage::Ready);
                ended(true);
                return Ok(());
            };
            log::warn!("lossless: the pairing did not finish: {trouble:?}");
            if trouble == Trouble::Key {
                lossless.now().key = None;
            }
            ended(false);
            Err(match trouble {
                Trouble::Key => "Spotify did not take this API key".to_owned(),
                Trouble::Account(_) => {
                    "The TV was picked from another Spotify account than the one signed in here"
                        .to_owned()
                }
                Trouble::Waited => "Nobody picked the TV in the Spotify app".to_owned(),
                Trouble::Failed(_) => "The pairing did not finish. Try again".to_owned(),
            })
        })
    }

    /// Calls off what is under way. Dropping a pairing ends its Soloist.
    pub fn cancel(&self) {
        let mut now = self.now();
        if !matches!(now.stage, Stage::Runtime | Stage::Program | Stage::Pairing) {
            return;
        }
        if let Some(task) = now.task.take() {
            task.abort();
        }
        now.stage = Stage::Idle;
        now.trouble = None;
    }
}

/// Said when the TV has too little room for the add-on.
#[derive(Debug)]
struct NoRoom(u64);

impl std::fmt::Display for NoRoom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Lossless needs {ROOM_MB} MB free on the TV, and there are {}",
            self.0
        )
    }
}

impl std::error::Error for NoRoom {}

/// `$HOME/lossless`, where `soloist/run.sh` and `soloist/pa.sh` find the runtime too.
fn folder() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_owned());
    PathBuf::from(home).join("lossless")
}

/// Asks the next start to remove the add-on (see `sweep`).
fn marker() -> PathBuf {
    folder().with_extension("remove")
}

/// Whether the runtime this sonorad needs is on the TV, whole.
pub fn runtime_there() -> bool {
    std::fs::read_to_string(folder().join(MARK)).is_ok_and(|version| version.trim() == VERSION)
}

/// Has the next start remove the add-on: this one may be playing through it.
pub fn ask_removal() -> Result<()> {
    let marker = marker();
    std::fs::write(&marker, []).with_context(|| format!("cannot write {}", marker.display()))
}

/// For a start, before anything looks at Soloist: removes the add-on when the last run was asked to,
/// and leaves Soloist off while the runtime it needs is not there. Blocking.
pub fn sweep() {
    let marker = marker();
    if marker.exists() {
        let removed = soloist::remove().and_then(|()| {
            match std::fs::remove_dir_all(folder()) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => std::fs::remove_file(&marker),
            }
            .context("cannot clear the lossless folder")
        });
        match removed {
            Ok(()) => log::info!("lossless: removed"),
            Err(error) => log::warn!("lossless: cannot remove all of it: {error:#}"),
        }
    }
    if soloist::ready() && !runtime_there() {
        log::warn!("lossless: its runtime is missing or older, playing through librespot");
        if let Err(error) = soloist::enable(false) {
            log::warn!("lossless: cannot switch Soloist off: {error:#}");
        }
    }
}

/// Fetches the runtime and puts it in place whole, over an older one. `told` hears how much has
/// come, in percent.
pub async fn install_runtime(told: impl Fn(u8)) -> Result<()> {
    if let Some(free) = crate::about::disk_free().map(|bytes| bytes >> 20)
        && free < ROOM_MB
    {
        return Err(NoRoom(free).into());
    }
    log::info!("lossless: fetching the runtime, version {VERSION}");
    let http = reqwest::Client::builder()
        .connect_timeout(CONNECT_PATIENCE)
        .timeout(DOWNLOAD_PATIENCE)
        .build()
        .context("cannot build an http client")?;
    let mut response = http
        .get(ARCHIVE)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .context("cannot fetch the runtime")?;
    let mut bytes = Vec::with_capacity(ARCHIVE_BYTES);
    while let Some(chunk) = response
        .chunk()
        .await
        .context("cannot read the runtime's archive")?
    {
        ensure!(
            bytes.len() + chunk.len() <= ARCHIVE_BYTES,
            "the runtime's archive is larger than it should be"
        );
        bytes.extend_from_slice(&chunk);
        told((bytes.len() * 100 / ARCHIVE_BYTES) as u8);
    }
    let sum: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    ensure!(
        sum == ARCHIVE_SHA256,
        "the runtime's archive is not the one it should be"
    );
    tokio::task::spawn_blocking(move || put_in_place(&bytes, &folder())).await??;
    log::info!("lossless: the runtime is installed");
    Ok(())
}

/// Unpacks beside `folder` and only then takes its place, so a TV switched off halfway has the old
/// one or none.
fn put_in_place(archive: &[u8], folder: &Path) -> Result<()> {
    let new = folder.with_extension("new");
    std::fs::remove_dir_all(&new).ok();
    unpack(archive, &new).inspect_err(|_| {
        std::fs::remove_dir_all(&new).ok();
    })?;
    std::fs::remove_dir_all(folder).ok();
    std::fs::rename(&new, folder)
        .with_context(|| format!("cannot move the runtime to {}", folder.display()))
}

/// Unpacks a gzipped tar of plain files into `folder`, one file at a time.
fn unpack(archive: &[u8], folder: &Path) -> Result<()> {
    let mut tar = flate2::read::GzDecoder::new(archive);
    let mut header = [0u8; TAR_BLOCK];
    loop {
        tar.read_exact(&mut header)
            .context("the runtime's archive is cut short")?;
        if header.iter().all(|byte| *byte == 0) {
            return Ok(());
        }
        let name = PathBuf::from(field(&header[..100]));
        ensure!(
            name.components()
                .all(|part| matches!(part, Component::Normal(_)))
                && matches!(header[156], b'0' | 0),
            "the runtime's archive holds something else than files"
        );
        let mode = u32::from_str_radix(field(&header[100..108]).trim(), 8)?;
        let size = usize::from_str_radix(field(&header[124..136]).trim(), 8)?;
        let mut data = vec![0; size.div_ceil(TAR_BLOCK) * TAR_BLOCK];
        tar.read_exact(&mut data)
            .context("the runtime's archive is cut short")?;
        data.truncate(size);
        let path = folder.join(&name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, &data)
            .and_then(|()| {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode & 0o755))
            })
            .with_context(|| format!("cannot write {}", path.display()))?;
    }
}

/// A tar header's field as text, up to its first NUL.
fn field(bytes: &[u8]) -> &str {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end]).unwrap_or("")
}
