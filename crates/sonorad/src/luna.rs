//! Calling webOS's Luna bus through `luna-send`, the one client every rooted TV has.
//!
//! `luna-send` prints into a pipe or a file as long as its stdin is not the caller's (it is
//! always `/dev/null` here). Subscriptions are long-lived children that the kernel ends with
//! sonorad, since `std::process::exit` skips `kill_on_drop`; one left behind all the same (sonorad
//! died before the child asked for that) is ended by the next `subscribe` to the same call.

use std::process::Stdio;
use std::time::Duration;

use anyhow::{Result, anyhow};
use tokio::process::{Child, Command};

pub const LUNA_SEND: &str = "/usr/bin/luna-send";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether this is webOS, where `luna-send` exists.
pub fn available() -> bool {
    std::path::Path::new(LUNA_SEND).exists()
}

/// Calls a service once and waits up to 5 s for it; the answer itself is not read.
pub async fn call(uri: &str, payload: &str) -> Result<()> {
    if !available() {
        return Err(anyhow!("not on webOS"));
    }
    let ran = Command::new(LUNA_SEND)
        .args(["-n", "1", uri, payload])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match tokio::time::timeout(CALL_TIMEOUT, ran).await {
        Ok(Ok(code)) if code.success() => Ok(()),
        Ok(Ok(code)) => Err(anyhow!("luna-send exited with {code}")),
        Ok(Err(error)) => Err(anyhow!("cannot run luna-send: {error}")),
        Err(_) => Err(anyhow!("luna-send did not answer in 5 s")),
    }
}

/// Calls a service once and answers what it printed, waiting up to 5 s.
pub async fn ask(uri: &str, payload: &str) -> Result<String> {
    if !available() {
        return Err(anyhow!("not on webOS"));
    }
    let ran = Command::new(LUNA_SEND)
        .args(["-n", "1", uri, payload])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(CALL_TIMEOUT, ran).await {
        Ok(Ok(out)) if out.status.success() => {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        }
        Ok(Ok(out)) => Err(anyhow!("luna-send exited with {}", out.status)),
        Ok(Err(error)) => Err(anyhow!("cannot run luna-send: {error}")),
        Err(_) => Err(anyhow!("luna-send did not answer in 5 s")),
    }
}

/// Opens a subscription whose answers come one JSON object per line on the child's stdout. The
/// child ends with sonorad, and also when the thread that opened it ends, so a caller resubscribes
/// when it exits.
pub fn subscribe(uri: &str, payload: &str) -> Result<Child> {
    reap_orphans(uri);
    let sonorad = std::process::id();
    let mut command = Command::new(LUNA_SEND);
    command
        .args(["-i", uri, payload])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // SAFETY: only async-signal-safe calls run between fork and exec
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            // sonorad ended before the line above: nobody would read this subscription
            if libc::getppid() as u32 != sonorad {
                libc::_exit(0);
            }
            Ok(())
        });
    }
    command
        .spawn()
        .map_err(|error| anyhow!("cannot run luna-send: {error}"))
}

/// Ends the `luna-send` subscriptions to `uri` whose parent is gone (init adopted them).
fn reap_orphans(uri: &str) {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<i32>().ok())
        else {
            continue;
        };
        let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        let args: Vec<&[u8]> = cmdline.split(|b| *b == 0).collect();
        let ours = args.first().is_some_and(|a| *a == LUNA_SEND.as_bytes())
            && args.contains(&b"-i".as_slice())
            && args.contains(&uri.as_bytes());
        if !ours || parent(pid) != Some(1) {
            continue;
        }
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        log::info!("luna: ended a subscription a previous sonorad left behind ({pid})");
    }
}

/// The parent pid from `/proc/<pid>/stat` (the field after the command, which may hold spaces).
fn parent(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}
