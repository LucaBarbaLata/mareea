//! `sonorad pacat <pacat args>`: the end of the TV's ALSA route (see `tv/asoundrc`).
//!
//! alsa-lib's `file` plugin writes Sonora's output into a pipe to `pacat`, and nothing paces that
//! writer (the plugin's `null` slave is always ready), so the pipe stays full: 64 kB, 370 ms of
//! audio waiting before PulseAudio's own buffer even starts. This shrinks the pipe on stdin to one
//! page (23 ms), then becomes `pacat`, so what is heard lags only by pacat's `--latency-msec`.

use std::os::unix::process::CommandExt as _;
use std::process::Command;

use anyhow::{Result, anyhow};

const PACAT: &str = "/usr/bin/pacat";
/// The pipe's size; Linux rounds it up to whole pages and never goes below one.
const PIPE_BYTES: libc::c_int = 4096;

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
    let error = Command::new(PACAT).args(args).exec();
    Err(anyhow!("cannot run {PACAT}: {error}"))
}
