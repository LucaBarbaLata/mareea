//! What the app's Settings page says of itself: versions, the TV, what it takes of it, and where to
//! open it from another device.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

const SYSTEM: &str = "luna://com.webos.service.tv.systemproperty/getSystemInfo";
/// The Music Lite app on the TV, which carries sonorad and starts it.
const LOADER: &str =
    "/media/developer/apps/usr/palm/applications/com.lucariki.musiclite/appinfo.json";
const MB: u64 = 1 << 20;

#[derive(Serialize)]
pub struct About {
    version: &'static str,
    /// The commit it was built from and that commit's day; empty outside the repository.
    commit: &'static str,
    date: &'static str,
    /// The Sonora it is built on.
    sonora: &'static str,
    loader: Option<String>,
    /// Soloist's version while it plays here; without it librespot does.
    soloist: Option<String>,
    tv: Option<Tv>,
    uptime_s: u64,
    /// What sonorad, and Soloist with its PulseAudio, take of the TV's memory, and what is left of it.
    memory_mb: u64,
    soloist_mb: u64,
    memory_free_mb: Option<u64>,
    disk_free_mb: Option<u64>,
    /// The songs Soloist keeps on the TV, and the most it is to keep.
    cache_mb: u64,
    cache_max_mb: u64,
    /// Where the app opens from another device on the network, and what it asks for the first time.
    address: Option<String>,
    token: Option<String>,
}

#[derive(Serialize)]
struct Tv {
    model: String,
    webos: String,
    firmware: String,
}

/// Looks everything up anew. `playing_lossless`: whether Soloist plays here.
pub async fn read(playing_lossless: bool, uptime: Duration, token: Option<String>) -> About {
    let measured = tokio::task::spawn_blocking(|| {
        let sizes = sizes();
        let free = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|info| kilobytes(&info, "MemAvailable:"));
        (sizes, free, disk_free(), soloist::cached())
    });
    let (tv, measured) = tokio::join!(tv(), measured);
    let ((own, soloist_kb), memory_free, disk_free, cached) =
        measured.unwrap_or(((0, 0), None, None, 0));
    About {
        version: env!("CARGO_PKG_VERSION"),
        commit: env!("SONORAD_COMMIT"),
        date: env!("SONORAD_DATE"),
        sonora: env!("SONORAD_SONORA"),
        loader: loader(),
        soloist: playing_lossless
            .then(soloist::installed)
            .flatten()
            .map(|build| build.version),
        tv,
        uptime_s: uptime.as_secs(),
        memory_mb: own / 1024,
        soloist_mb: soloist_kb / 1024,
        memory_free_mb: memory_free.map(|kb| kb / 1024),
        disk_free_mb: disk_free.map(|bytes| bytes / MB),
        cache_mb: cached / MB,
        cache_max_mb: soloist::CACHE_MB,
        address: address(),
        token,
    }
}

async fn tv() -> Option<Tv> {
    let keys = r#"{"keys":["modelName","firmwareVersion","sdkVersion"]}"#;
    let answer = crate::luna::ask(SYSTEM, keys).await.ok()?;
    let value: Value = serde_json::from_str(answer.trim()).ok()?;
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(Tv {
        model: text("modelName")?,
        webos: text("sdkVersion").unwrap_or_default(),
        firmware: text("firmwareVersion").unwrap_or_default(),
    })
}

fn loader() -> Option<String> {
    let info: Value = serde_json::from_str(&std::fs::read_to_string(LOADER).ok()?).ok()?;
    info.get("version")?.as_str().map(str::to_owned)
}

/// The resident kilobytes of sonorad, and of what Soloist runs as.
fn sizes() -> (u64, u64) {
    let own = std::process::id().to_string();
    let mut sizes = (0, 0);
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_string_lossy();
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let command = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let soloists = String::from_utf8_lossy(&command).contains("/soloist/rt/");
        if *pid != *own && !soloists {
            continue;
        }
        let size = std::fs::read_to_string(entry.path().join("status"))
            .ok()
            .and_then(|status| kilobytes(&status, "VmRSS:"))
            .unwrap_or(0);
        match *pid == *own {
            true => sizes.0 += size,
            false => sizes.1 += size,
        }
    }
    sizes
}

/// The number after `name` in one of /proc's lists.
fn kilobytes(list: &str, name: &str) -> Option<u64> {
    let line = list.lines().find_map(|line| line.strip_prefix(name))?;
    line.split_whitespace().next()?.parse().ok()
}

/// The bytes free where sonorad keeps its things.
fn disk_free() -> Option<u64> {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_owned());
    let path = std::ffi::CString::new(Path::new(&home).as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: statvfs only fills the struct it is given, which all zeroes is a valid value of, and
    // the path is a C string that outlives the call.
    let stats = unsafe {
        let mut stats: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut stats) == 0).then_some(stats)?
    };
    Some(wide(stats.f_bavail) * wide(stats.f_frsize))
}

/// These counts have 32 bits on the TV and 64 elsewhere.
fn wide(count: impl Into<u64>) -> u64 {
    count.into()
}

/// The address on the network, when sonorad listens there. Connecting a UDP socket sends nothing;
/// it only has the system pick the interface.
fn address() -> Option<String> {
    let bind = std::env::var("SONORAD_BIND").unwrap_or_default();
    let port = bind.strip_prefix("0.0.0.0:")?;
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(format!("http://{}:{port}", socket.local_addr().ok()?.ip()))
}
