//! What the listener chose on the app's Settings page, kept in `$HOME/settings.json` so it holds for
//! every screen and over restarts. The UI gets all of it on its socket and sends back what changes.

use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const FILE: &str = "settings.json";
/// In minutes.
const DAY: u32 = 24 * 60;

/// Whether the full-screen player opens in night mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Night {
    /// As it was when it was last open.
    Last,
    /// From `night_from` to `night_until`.
    Hours,
    Always,
    Never,
}

/// The order of the Library's shelves, under what is pinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    /// What was played or added last first, as Spotify has it.
    Recent,
    Name,
    /// By who made the playlist or the album; artists by name.
    Creator,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Whether the radio of the last song goes on when the queue runs out.
    pub autoplay: bool,
    /// Whether the next song is shown in the last seconds of one.
    pub upnext: bool,
    /// After how many minutes without a key on Home the player opens by itself; 0 is never.
    pub idle_player: u32,
    /// Whether the player opens with the lyrics.
    pub lyrics: bool,
    /// Whether they light up word by word where the sheet can.
    pub lyrics_words: bool,
    /// How much later than measured they come, in milliseconds; earlier below 0.
    pub lyrics_shift: i32,
    pub night: Night,
    /// When night mode begins and ends for `Night::Hours`, in minutes after midnight.
    pub night_from: u32,
    pub night_until: u32,
    /// How bright night mode stays until a key is pressed, in percent.
    pub night_light: u32,
    /// Whether the blurred cover lights the background.
    pub ambient: bool,
    /// How far the app's slider takes the TV's volume; 100 is no limit.
    pub slider_max: u32,
    /// Whether the sleep timer turns the TV off too.
    pub sleep_off: bool,
    /// Whether each start asks if there is a newer Mareea.
    pub updates: bool,
    /// Whether the first start's wizard has been through its last page.
    pub welcomed: bool,
    pub library_sort: Sort,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            autoplay: true,
            upnext: true,
            idle_player: 1,
            lyrics: true,
            lyrics_words: true,
            lyrics_shift: 0,
            night: Night::Last,
            night_from: 22 * 60,
            night_until: 7 * 60,
            night_light: 12,
            ambient: true,
            slider_max: 40,
            sleep_off: true,
            updates: true,
            welcomed: false,
            library_sort: Sort::Recent,
        }
    }
}

impl Settings {
    /// What was kept, with the defaults for what was not. A file that cannot be read is all defaults.
    pub fn load() -> Self {
        let Ok(kept) = std::fs::read_to_string(path()) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&kept)
            .map(Self::held)
            .unwrap_or_else(|error| {
                log::warn!("settings: cannot read {FILE}, using the defaults: {error}");
                Self::default()
            })
    }

    /// These settings with the ones `change` names, as in `{"autoplay": false}`.
    pub fn with(&self, change: &Value) -> Result<Self> {
        let mut all = serde_json::to_value(self).context("cannot write the settings")?;
        let change = change
            .as_object()
            .ok_or_else(|| anyhow!("settings come as an object"))?;
        for (name, value) in change {
            let slot = all
                .get_mut(name)
                .ok_or_else(|| anyhow!("there is no setting `{name}`"))?;
            *slot = value.clone();
        }
        serde_json::from_value::<Self>(all)
            .map(Self::held)
            .context("that is no value of this setting")
    }

    /// Keeps them, whole or not at all: the TV can lose power at any moment.
    pub fn save(&self) -> Result<()> {
        let path = path();
        let new = path.with_extension("new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)
            .and_then(|()| std::fs::rename(&new, &path))
            .with_context(|| format!("cannot keep {}", path.display()))
    }

    /// Within what makes sense, whoever wrote them.
    fn held(mut self) -> Self {
        self.idle_player = self.idle_player.min(60);
        self.lyrics_shift = self.lyrics_shift.clamp(-1000, 1000);
        self.night_from = self.night_from.min(DAY - 1);
        self.night_until = self.night_until.min(DAY - 1);
        self.night_light = self.night_light.clamp(3, 100);
        self.slider_max = self.slider_max.clamp(5, 100);
        self
    }
}

fn path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_owned());
    PathBuf::from(home).join(FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_what_is_named() {
        let was = Settings::default();
        let now = was
            .with(&serde_json::json!({"autoplay": false, "night": "always"}))
            .unwrap();
        assert!(!now.autoplay);
        assert_eq!(now.night, Night::Always);
        assert_eq!(
            now,
            Settings {
                autoplay: false,
                night: Night::Always,
                ..was
            }
        );
    }

    #[test]
    fn refuses_what_is_no_setting() {
        let was = Settings::default();
        assert!(was.with(&serde_json::json!({"nonsense": 1})).is_err());
        assert!(was.with(&serde_json::json!({"autoplay": "maybe"})).is_err());
        assert!(was.with(&serde_json::json!([1])).is_err());
    }

    #[test]
    fn keeps_values_within_bounds() {
        let now = Settings::default()
            .with(&serde_json::json!({"slider_max": 900, "night_light": 0, "lyrics_shift": -5000}))
            .unwrap();
        assert_eq!(
            (now.slider_max, now.night_light, now.lyrics_shift),
            (100, 3, -1000)
        );
    }

    /// A file an older or a newer Mareea wrote still counts for what this one knows.
    #[test]
    fn reads_another_versions_file() {
        let read: Settings =
            serde_json::from_str(r#"{"autoplay": false, "from_the_future": 3}"#).unwrap();
        assert!(!read.autoplay);
        assert_eq!(read.slider_max, Settings::default().slider_max);
    }
}
