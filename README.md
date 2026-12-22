### ⚠️ This app is still in an experimental stage, feel free to try it and report any problems!
<div align="center">

<img src="./crates/sonorad/ui/logo.svg" alt="" width="72" height="72">

<h1>Mareea</h1>

<p align="center">
  <a href="#installation">Install</a>
  ·
  <a href="#how-it-works">How it works</a>
  ·
  <a href="https://github.com/sonorahq/sonora">Sonora</a>
</p>

![webOS](https://img.shields.io/badge/webOS-6-A50034?style=flat-square)
![Lossless](https://img.shields.io/badge/audio-lossless_FLAC-e5366f?style=flat-square)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-blue?style=flat-square)](./COPYING)
[![Built on Sonora](https://img.shields.io/badge/built_on-Sonora-6e3bdb?style=flat-square)](https://github.com/sonorahq/sonora)

### Spotify on an LG TV, the way it should feel

A lossless, remote-first music app for rooted LG webOS TVs, built on [Sonora](https://github.com/sonorahq/sonora)'s
Rust backend. It runs only while it is open.
</div>

<div align="center">
    <table>
      <tr>
        <td colspan="2">
          <img width="1920" height="1080" alt="Home" src="./crates/sonorad/docs/home.jpg" />
        </td>
      </tr>
      <tr>
        <td width="50%">
          <img width="1920" height="1080" alt="The full-screen player with synced lyrics" src="./crates/sonorad/docs/player.jpg" />
        </td>
        <td width="50%">
          <img width="1920" height="1080" alt="Search, with Spotify's genres" src="./crates/sonorad/docs/search.jpg" />
        </td>
      </tr>
      <tr>
        <td width="50%">
          <img width="1920" height="1080" alt="An album's page" src="./crates/sonorad/docs/album.jpg" />
        </td>
        <td width="50%">
          <img width="1920" height="1080" alt="The splash while the app starts" src="./crates/sonorad/docs/splash.jpg" />
        </td>
      </tr>
    </table>
</div>
<div align="center">
    <sub>
      As the TV draws it, at 1920×1080. The song in the player is made up, words and artwork included.
    </sub>
</div>

> [!IMPORTANT]
> **Mareea is not a piracy tool.**
>
> It plays what your Spotify account may play, through Spotify's own players: Soloist, which Spotify publishes for
> developers, and librespot. It needs Spotify Premium, never saves or exports a stream, and ships no Spotify program:
> Soloist is fetched from Spotify for you, as Spotify's documentation says.

## Features

- **Home, Search and Library**: Spotify's home feed, search with a best match, filters and its genres, your playlists,
  saved albums and followed artists, sorted your way with your pins on top, and pages for albums, playlists, artists,
  profiles and genres.
- **Your library from the couch**: save, pin and rename playlists, find a song in a long one by typing, and undo a
  removal.
- **Lossless as an add-on**: 320 kbps through librespot as it comes, and FLAC through Spotify's Soloist once you ask for it. It is
  downloaded from inside the app and can be removed again, so it takes no room unless you want it.
- **Set up with your phone**: pick the TV in the Spotify app and you are signed in. Nothing to type with the remote.
- **A full-screen player** with synced lyrics, word by word where the source has it, from Spotify, Apple Music,
  Musixmatch and LRCLIB, moved onto Spotify's own timing. Pick a line to play from it.
- **Spotify Connect while the app is open**: the TV is on your phone's device list, shuffle, repeat and the queue stay
  the same in Spotify's apps, what your phone plays shows up and can be steered from the TV, *Play on this TV* moves
  it over, and a Jam starts from a QR code.
- **Radio** of a song, album, playlist or artist, and autoplay when the queue runs out.
- **Made for the couch**: the D-pad and the Magic Remote's pointer, a menu on a held OK, a night mode that dims the
  whole screen, shows the time and can come on by itself, a sleep timer that turns the TV off, a volume slider that
  never takes the TV to full, and no screen saver over the player.
- **Nothing in the background**: the app starts its backend when it opens and ends it when you leave. Closed, it takes
  no memory, no CPU and no place on your phone's device list.

## Requirements

- An LG TV with webOS 6 (made on an OLED55A13LA, webOS 6.5.3), **rooted**, with
  [Homebrew Channel](https://github.com/webosbrew/webos-homebrew-channel).
- Spotify Premium.
- For lossless: a Soloist API key from [Spotify's developer dashboard](https://developer.spotify.com/dashboard/soloist).

## Installation

### With Homebrew Channel

In Homebrew Channel on the TV, open the settings, pick *Add repository* and give it this address:

```
https://raw.githubusercontent.com/LucaBarbaLata/mareea/repo/apps.json
```

*Mareea* is then in its list, and so is every new version. To spare the remote the typing, this opens the same dialog filled in, from
a shell on the TV:

```sh
luna-send -n 1 luna://com.webos.applicationManager/launch '{"id": "org.webosbrew.hbchannel", "params": {"launchMode": "addRepository", "url": "https://raw.githubusercontent.com/LucaBarbaLata/mareea/repo/apps.json"}}'
```

### With webOS Dev Manager

Download the `.ipk` of the newest [release](https://github.com/LucaBarbaLata/mareea/releases/latest) on your computer. In
[Dev Manager](https://github.com/webosbrew/dev-manager-desktop), with the TV added, open *Apps* and *Install*, and pick the file.

### Updates

Mareea asks GitHub for the newest version at every start, says so once when there is one, and offers it in *Settings › About*.
Homebrew Channel installs it. *Look for updates* there turns the question off.

### The first start

Open *Mareea* on the TV with your phone on the same Wi-Fi, and follow the screen:

1. **Sign in**: in the Spotify app, tap the devices icon and pick *LG webOS TV (Mareea)*.
2. **Lossless**, if you want it: Mareea downloads Soloist, shows a QR code for the page to paste your API key on, and asks you to
   pick the TV once more. *Settings › Spotify* sets it up or removes it later.

If your phone does not see the TV, there is a way over SSH too, with Mareea closed:

```sh
A=/media/developer/apps/usr/palm/applications/com.lucariki.mareea
sh $A/bin/cli.sh login           # Spotify's sign-in in a browser: follow what it prints
sh $A/bin/cli.sh soloist pair    # lossless
```

## How it works

```text
 launch ─▶ the app's page (ui/index.html): the splash's way in, then the glow
              │ app.js ─▶ Homebrew Channel exec ─▶ bin/start.sh ─▶ sonorad on 127.0.0.1:8961
              │                                                    │ Spotify (librespot), Soloist, lyrics,
              │                                                    │ Spotify Connect, the TV's volume
 Home ◀───────┴──────────── API and WebSocket ◀────────────────────┘
 leave ─▶ the music stops, sonorad ends, and Soloist and its PulseAudio with it
```

- **sonorad** (`crates/sonorad`) is Sonora's Spotify backend without a window: an HTTP and WebSocket API on
  `127.0.0.1:8961`, which the app's own page talks to. It ends once the app leaves the screen (the screen saver does
  not count) or no page of it stays connected. It serves the same UI to a laptop on the network too.
- **Who may use the API**: the app's own page, with a secret `bin/start.sh` makes for every run and Homebrew Channel hands to that page
  alone; and a laptop with the token from *Settings › About*. No other page in the TV's browser, and nobody else on the Wi-Fi.
- **The first start** has no account to serve, so sonorad only answers the wizard and lists the TV on the network the way
  Spotify Connect speakers do. The pick hands over the account.
- **The lossless add-on** is what Soloist needs to run on a soft-float TV: Ubuntu's armhf libraries and PulseAudio, from this
  repository's [`lossless`](https://github.com/LucaBarbaLata/mareea/tree/lossless) branch, checked by its SHA-256. Soloist itself
  comes from Spotify.
- **Soloist** plays into a private PulseAudio, as webOS's own (an LG fork of PulseAudio 9) drops every client but LG's
  libpulse; LG's `pacat` carries it over. A small shim keeps Soloist's stream at full level, so the TV's own volume is
  the one that moves.
- **The UI** (`crates/sonorad/ui`) is plain HTML, CSS and JavaScript for the TV's Chromium 79, and moves only
  transforms and opacity, as the TV's GPU is short of fill rate.
- Every launch writes one `startup:` line to `/tmp/mareea.log` with the time of each step.

## Development

### Building

On Linux (or WSL), for the TV's armv7 soft-float userland with glibc 2.28:

```sh
rustup target add armv7-unknown-linux-gnueabi
cargo install --locked cargo-zigbuild
python3 -m venv ~/.venvs/zig && ~/.venvs/zig/bin/pip install ziglang
crates/sonorad/tools/sysroot.sh          # the ALSA library to link against
. crates/sonorad/tools/webos-env.sh
cargo zigbuild --release -p sonorad --target armv7-unknown-linux-gnueabi.2.28
```

Then `crates/sonorad/deploy.sh <tv address>` packs it into an IPK (`webos/build_ipk.py`) and installs it over SSH, through Homebrew
Channel. It takes a downloaded `.ipk` as a second argument too.


| Path | What it is |
| --- | --- |
| `crates/sonorad/src` | the backend: `serve.rs` (its state and start) with `serve/` (API, queue, library, Connect, the app's lifetime), `setup.rs` (the first start), `lossless.rs` (the add-on), `update.rs` |
| `crates/sonorad/ui-src` | the TV's UI in parts, which every build joins into `ui/app.js` (`tools/join_ui.py`) |
| `crates/sonorad/ui` | its page and styles, the splash, the logo (`logo.svg`) and the phone's page for the API key (`key.html`) |
| `crates/sonorad/webos` | the app: loader, `bin/start.sh`, Soloist's scripts, `build_ipk.py`, `build_lossless.py`, `render_icons.py` |
| `crates/sonorad/tools` | `uitest.py` (the UI in headless Chromium, read-only), `readme_shots.py`, `volguard.sh` |
| `crates/sonorad/librespot-core` | librespot-core with a dealer that reconnects (its README says why) |
| `crates/spotify`, `crates/soloist`, `crates/music`, ... | the parts of Sonora it is built from |

The other crates are [Sonora](https://github.com/sonorahq/sonora)'s, the native desktop client this is built on, taken at
[`7738b8d8`](https://github.com/sonorahq/sonora/commit/7738b8d8) with a few changes for the TV and their history kept.
GitHub looks once a week for what Sonora changed in them since and opens an issue about it; nothing is taken over untried.

### Releasing

Push a tag, and GitHub lints, tests and builds that version, publishes it with its IPK and notes from the commits since the last
one, and offers it in Homebrew Channel (the `repo` branch):

```sh
git tag v1.4.0 && git push origin v1.4.0
```

The tag alone names the version. Every push to `main` is built too, and its IPK stays with the run for 14 days.

## Credits

- [Sonora](https://github.com/sonorahq/sonora): the Spotify backend, lyrics and Soloist support this is built on.
- [librespot](https://github.com/librespot-org/librespot): Spotify's protocol, playback and Connect.
- [Homebrew Channel](https://github.com/webosbrew/webos-homebrew-channel) and the webOS Brew community.
- [Inter](https://github.com/rsms/inter) (SIL Open Font License 1.1), [Hugeicons](https://hugeicons.com) (MIT) and
  [Lucide](https://lucide.dev) (ISC) in the UI; PulseAudio and its libraries from Ubuntu in the lossless add-on.

## License

Mareea is free software, released under the [GNU General Public License version 3 or later](COPYING), as Sonora
is.

It is an unofficial client, not affiliated with, endorsed by or sponsored by Spotify AB or LG Electronics. Spotify is
a trademark of Spotify AB.
