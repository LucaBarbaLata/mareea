//! `sonorad pacat <pacat args>`: the end of the TV's ALSA route (see `tv/asoundrc`) and of Soloist's.
//!
//! alsa-lib's `file` plugin writes Sonora's output into a pipe to `pacat`, and nothing paces that
//! writer (the plugin's `null` slave is always ready), so the pipe stays full: 64 kB, 370 ms of
//! audio waiting before PulseAudio's own buffer even starts. This shrinks the pipe on stdin to one
//! page (23 ms), then becomes `pacat`, so what is heard lags only by pacat's `--latency-msec`.
//!
//! `sonorad unmute <pid>` runs beside Soloist's pacat for its first moments. webOS starts its
//! PulseAudio anew when the TV wakes up, and a stream opened there before LG's audiod has joined
//! stays at no volume for good: nothing is heard, though everything plays (Luca, 2026-12-03).

use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};

const PACAT: &str = "/usr/bin/pacat";
const PACTL: &str = "/usr/bin/pactl";
/// The pipe's size; Linux rounds it up to whole pages and never goes below one.
const PIPE_BYTES: libc::c_int = 4096;
/// Says that this is Soloist's pacat. The loop that runs it (`soloist/pa.sh` on the TV) starts it
/// again when it ends; the ALSA route's is not started again, so that one is never ended here.
const SOLOISTS: &str = "--client-name=Soloist";
/// How often and how many times a new stream's volume is looked at, until it can be heard.
const LOOK: Duration = Duration::from_secs(2);
const LOOKS: usize = 30;
/// The least volume that counts as heard, of PulseAudio's 65536. The muted stream was at 30.
const HEARD: u32 = 655;
/// What LG's audiod calls itself in PulseAudio.
const AUDIOD: &str = "application.name = \"AudioD\"";

/// Shrinks the pipe on stdin and runs pacat in this process. Returns only when that fails.
pub fn pacat(args: &[String]) -> Result<()> {
    // SAFETY: fcntl on fd 0 with F_SETPIPE_SZ only resizes the pipe; it fails harmlessly with
    // EBADF or EINVAL when stdin is not a pipe, and pacat then runs on whatever stdin is.
    let set = unsafe { libc::fcntl(0, libc::F_SETPIPE_SZ, PIPE_BYTES) };
    if set < 0 {
        eprintln!(
            "sonorad pacat: cannot shrink the pipe: {}",
            std::io::Error::last_os_error()
        );
    }
    if args.iter().any(|arg| arg == SOLOISTS)
        && let Err(error) = leave_unmute()
    {
        eprintln!("sonorad pacat: {error:#}");
    }
    let error = Command::new(PACAT).args(args).exec();
    Err(anyhow!("cannot run {PACAT}: {error}"))
}

/// Leaves `sonorad unmute` running for this process, which is about to become pacat. A shell starts
/// it and ends at once, so init reaps it later and not pacat, which would not.
fn leave_unmute() -> Result<()> {
    let program = std::env::current_exe().context("cannot find this program")?;
    Command::new("/bin/sh")
        .args(["-c", "\"$0\" unmute \"$1\" &"])
        .arg(program)
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .status()
        .context("cannot start the volume check")?;
    Ok(())
}

/// Ends the pacat with this pid if its stream cannot be heard though audiod is there, so it is started
/// again and gets the volume it should have. Until then, or until it can be heard, it keeps looking.
pub fn unmute(pid: Option<&str>) -> Result<()> {
    let pid: libc::pid_t = pid
        .and_then(|pid| pid.parse().ok())
        .filter(|pid| *pid > 1)
        .context("usage: sonorad unmute <pid of pacat>")?;
    for _ in 0..LOOKS {
        sleep(LOOK);
        if !is_pacat(pid) {
            return Ok(());
        }
        let Some(volume) = stream_volume(&pulse("sink-inputs")?, pid) else {
            continue;
        };
        if volume >= HEARD {
            return Ok(());
        }
        if pulse("clients")?.contains(AUDIOD) {
            eprintln!("sonorad unmute: pacat {pid} is at volume {volume}, starting it again");
            // SAFETY: kill only sends a signal, to a process just seen to be pacat.
            unsafe { libc::kill(pid, libc::SIGTERM) };
            return Ok(());
        }
    }
    bail!("pacat {pid} could not be heard, and audiod did not come")
}

/// Whether the process with this pid is (still) pacat.
fn is_pacat(pid: libc::pid_t) -> bool {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .is_ok_and(|program| program.file_name() == Path::new(PACAT).file_name())
}

/// What webOS's PulseAudio lists of `what`.
fn pulse(what: &str) -> Result<String> {
    let listed = Command::new(PACTL)
        .args(["list", what])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("cannot run {PACTL}"))?;
    Ok(String::from_utf8_lossy(&listed.stdout).into_owned())
}

/// The volume of the stream the process with this pid plays, out of PulseAudio's list of them, as in
/// `Volume: front-left: 30 /   0% / -200.36 dB,   front-right: ...`.
fn stream_volume(listed: &str, pid: libc::pid_t) -> Option<u32> {
    let owner = format!("application.process.id = \"{pid}\"");
    let stream = listed
        .split("Sink Input #")
        .find(|stream| stream.contains(&owner))?;
    let volume = stream
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("Volume:"))?;
    volume
        .split(':')
        .nth(1)?
        .split('/')
        .next()?
        .trim()
        .parse()
        .ok()
}
