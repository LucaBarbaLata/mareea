# librespot-core, with a dealer that does not give up

`librespot-core` of [sonorahq/librespot](https://github.com/sonorahq/librespot) at `c3bbdf7`, the rev the
workspace pins for the other librespot crates. The workspace's `Cargo.toml` patches it in, for them too. MIT (`LICENSE`).

The dealer is the WebSocket Spotify tells a device over what the account's other devices play. What is changed in `src/dealer/mod.rs`:

- A failed read of the address or token ended the dealer's task (`get_url() => e }?`), without a word in the log and for the rest
  of the session. Now it is tried again after 10 s, as a failed connection was.
- Reading them, and connecting, may take 15 s each (`CONNECT_TIMEOUT`), where they could wait for minutes.
- It connects again as soon as the machine wakes up from a suspend (`suspended()`), not at the next ping.

Besides that, `Cargo.toml` is the original without its workspace, `build.rs` gives fixed values where the original asks git,
and `tests/` is left out. Not fixed in librespot's `dev` as of 2026-12-03.

**When the librespot rev moves**: copy `core/src` of the new rev here, put the dealer change back
(`diff -r` against the old rev's `core/src` shows it), and set the rev in `Cargo.toml` and `build.rs`. Once librespot has the
fix, drop this folder, the second `[patch]` and the `exclude` in the workspace's `Cargo.toml`.
