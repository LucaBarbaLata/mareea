//! Whether there is a newer Mareea, from the list Homebrew Channel offers it by (the branch `repo`,
//! written at each release by `webos/build_repo.py`). It is only looked up here: the UI has Homebrew
//! Channel install it, which checks the download against the hash.

use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};

const LIST: &str = "https://raw.githubusercontent.com/LucaBarbaLata/mareea/repo/apps.json";
/// Where a release's files are, and nothing else is taken from.
const RELEASES: &str = "https://github.com/LucaBarbaLata/mareea/releases/download/";
const APP: &str = "com.lucariki.mareea";
const PATIENCE: Duration = Duration::from_secs(15);

/// A release newer than this sonorad, as the UI hands it to Homebrew Channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Newer {
    pub version: String,
    url: String,
    sha256: String,
    size_mb: u64,
}

#[derive(Deserialize)]
struct List {
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    manifest: Manifest,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    version: String,
    ipk_url: String,
    ipk_hash: Hash,
    ipk_size: u64,
}

#[derive(Deserialize)]
struct Hash {
    sha256: String,
}

/// The newest release, when it is newer than this sonorad.
pub async fn look() -> Result<Option<Newer>> {
    let body = reqwest::Client::builder()
        .timeout(PATIENCE)
        .build()
        .context("cannot build an http client")?
        .get(LIST)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .context("cannot reach the list of releases")?
        .text()
        .await
        .context("cannot read the list of releases")?;
    pick(&body, env!("CARGO_PKG_VERSION"))
}

/// The release `list` offers, when it is newer than `own`.
fn pick(list: &str, own: &str) -> Result<Option<Newer>> {
    let list: List = serde_json::from_str(list).context("cannot read the list of releases")?;
    let Manifest {
        version,
        ipk_url,
        ipk_hash: Hash { sha256 },
        ipk_size,
    } = list
        .packages
        .into_iter()
        .find(|package| package.id == APP)
        .context("the list of releases has no Mareea")?
        .manifest;
    let own = numbers(own).context("cannot read this version")?;
    if numbers(&version).context("cannot read the newest version")? <= own {
        return Ok(None);
    }
    ensure!(
        ipk_url.starts_with(RELEASES)
            && sha256.len() == 64
            && sha256.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "the newest release is not where it should be"
    );
    Ok(Some(Newer {
        version,
        url: ipk_url,
        sha256,
        size_mb: ipk_size.div_ceil(1 << 20),
    }))
}

/// A version's three numbers, which compare as versions do.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(version: &str, url: &str, sha256: &str) -> String {
        serde_json::json!({"packages": [
            {"id": "some.other.app", "manifest": {"version": "9.9.9", "ipkUrl": "x", "ipkHash": {"sha256": "x"}, "ipkSize": 1}},
            {"id": APP, "manifest": {"version": version, "ipkUrl": url, "ipkHash": {"sha256": sha256}, "ipkSize": 11_534_337}},
        ]})
        .to_string()
    }

    fn offered(version: &str) -> String {
        list(
            version,
            &format!("{RELEASES}v{version}/a.ipk"),
            &"a1".repeat(32),
        )
    }

    #[test]
    fn offers_only_what_is_newer() {
        let newer = pick(&offered("1.10.0"), "1.9.9").unwrap().unwrap();
        assert_eq!((newer.version.as_str(), newer.size_mb), ("1.10.0", 12));
        assert_eq!(pick(&offered("1.4.1"), "1.4.1").unwrap(), None);
        assert_eq!(pick(&offered("1.4.1"), "1.5.0").unwrap(), None);
    }

    #[test]
    fn takes_a_release_from_nowhere_else() {
        let hash = "a1".repeat(32);
        assert!(pick(&list("2.0.0", "https://example.com/a.ipk", &hash), "1.0.0").is_err());
        assert!(
            pick(
                &list("2.0.0", &format!("{RELEASES}a.ipk"), "short"),
                "1.0.0"
            )
            .is_err()
        );
        assert!(pick(&list("2.0", &format!("{RELEASES}a.ipk"), &hash), "1.0.0").is_err());
        assert!(pick(r#"{"packages": []}"#, "1.0.0").is_err());
    }
}
