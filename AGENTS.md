# Mareea

A Spotify app for rooted LG webOS TVs, app id `com.lucariki.mareea`. A headless Rust backend (`sonorad`) and a web UI made for
the remote, in one IPK. It runs only while the app is open: nothing in init.d, no loop.

Built from [Sonora](https://github.com/sonorahq/sonora)'s crates (GPL-3.0-or-later). Cargo workspace, edition 2024.

## Layout

```
crates/sonorad/          the app: src/ (API, queue, Spotify Connect, the app's lifetime), ui/ (the TV's page),
                         ui-src/ (its script in parts, joined into ui/app.js, which git does not keep),
                         webos/ (IPK sources and build_ipk.py), tools/, deploy.sh, librespot-core/ (a patched copy)
crates/spotify/          Sonora's Spotify provider, on librespot
crates/soloist/          Spotify's Soloist, the lossless player: its download, pairing and driving
crates/music/ sound/     provider traits and models; decoders, output, equalizer
crates/lyrics/ lyric-sources/ logic/ widevine/
```

`src/serve.rs` holds the backend's state (`App`, `Inner`) and `serve/` what it does, a file for each part: `queue` (what plays and
comes next), `follow` (keeping up with Soloist's own queue), `connect`, `lists`, `library`, `words` (lyrics), `sleep`, `warm` (the
stash), `life`, and the endpoints in `api`, `pages` and `system`.

Everything but `crates/sonorad` is Sonora's, taken at the upstream commit `UPSTREAM` names, with changes in `music`, `soloist`,
`sound` and `spotify`. Keep those changes small and the paths as they are, so upstream's later changes still apply as patches.

Sonora's changes are never merged by themselves. Once a week GitHub opens an issue naming what is new in these crates
(`tools/upstream.py`, which also runs by hand and then only prints). What is worth having goes on a branch and is tried on a TV
before `main`; then `UPSTREAM` moves on.

## Rules

- **Never call the Spotify Web API.** No `api.spotify.com`, no client secret. Data comes from librespot's `spclient`.
- **Never ship Spotify's Soloist program**, in the repository, an IPK or a release. It is fetched from Spotify for each listener.
- **The lossless add-on's archive never changes under its version.** `src/lossless.rs` pins its commit, size and SHA-256 on the
  `lossless` branch; a changed runtime is a new version, built by `webos/build_lossless.py`.
- **Nothing outlives the app.** Whatever `bin/start.sh` starts ends with it.
- **Only write to `/media/developer/mareea`, the app's own folder and `/tmp/mareea*`** on the TV. Never to system partitions, and
  never to another app's files.
- **Never raise the TV's volume by itself.** Run `tools/volguard.sh` on the TV before any playback test.
- **The UI runs on Chromium 79.** No `?.`, `??` or `replaceAll` in JavaScript; no flex `gap`, `aspect-ratio` or `inset` in CSS.
  Animate transform and opacity only: the TV's GPU is short of fill rate.
- **Everything works with the D-pad alone** as well as with the Magic Remote's pointer.
- **Generated files are regenerated, never edited**: `ui/app.js` with `tools/join_ui.py` (every build does it), the
  icons with `webos/render_icons.py`, the splash's glows with `webos/render_glows.py`.
- **The repository is public.** No tokens, credentials or private notes in it.

## Building and checks

```sh
. crates/sonorad/tools/webos-env.sh
cargo zigbuild --release -p sonorad --target armv7-unknown-linux-gnueabi.2.28
cargo-zigbuild clippy -p sonorad -p soloist -p spotify --all-targets --target armv7-unknown-linux-gnueabi.2.28
crates/sonorad/deploy.sh <tv address> [all|ui]
```

On the computer itself, what GitHub also runs on every push (a release waits for it; it needs ALSA's development package):

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
crates/sonorad/tools/check_ui.sh      # whether Chromium 79 can read the UI; needs node
```

Plain `cargo clippy --target` finds no C compiler for the TV and leaves a broken CMake cache behind: use the line above.
The README says what the build needs outside git.

## Style

- A `///` comment on every type and on every function whose behaviour its name does not say.
- `anyhow::Result` at boundaries with lowercase `.context("cannot …")`. Logs are prefixed by subsystem (`"serve: …"`).
- Conventional Commits: `type(scope): description`, imperative, lowercase, no trailing period.
