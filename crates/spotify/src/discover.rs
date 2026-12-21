//! Signing in from the listener's phone. The device lists itself in Spotify's apps on the same
//! network (Spotify Connect over mDNS), and picking it there hands over the account.

use anyhow::{Context as _, Result};
use futures::StreamExt as _;
use librespot_core::authentication::Credentials;
use librespot_core::config::DeviceType;
use librespot_discovery::Discovery;

use crate::auth::{self, AuthConfig};

/// The account one of Spotify's apps handed over, for `SpotifyProvider::sign_in_picked`.
pub struct Picked(Credentials);

impl Picked {
    pub(crate) fn into_credentials(self) -> Credentials {
        self.0
    }
}

/// Waits for the first pick of a device called `name`. The listing ends with it, or when this is
/// dropped. The account is only encrypted for this device's id, which the session then has too.
pub(crate) async fn await_pick(config: &AuthConfig, name: &str) -> Result<Picked> {
    let device = auth::device_id(&config.cache_dir);
    let mut discovery = Discovery::builder(device, config.client_id.clone())
        .name(name.to_owned())
        .device_type(DeviceType::Tv)
        .launch()
        .context("cannot list this device on the network")?;
    let picked = discovery.next().await;
    discovery.shutdown().await;
    picked
        .map(Picked)
        .context("this device can no longer be found on the network")
}
