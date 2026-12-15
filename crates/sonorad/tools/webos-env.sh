. "$HOME/.cargo/env"
. "$HOME/.venvs/zig/bin/activate"
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_SYSROOT_DIR=$HOME/webos-sysroot
export PKG_CONFIG_LIBDIR=$HOME/webos-sysroot/usr/lib/pkgconfig
# Soloist (armhf) runs on the TV through its own runtime, which the Music Lite app carries; see
# crates/sonorad/CLAUDE.md. Only a default: bin/start.sh and bin/cli.sh set both when sonorad runs,
# so a binary built with the old Music app's paths still runs Music Lite's own.
export SONORA_SOLOIST_LOADER=/media/developer/apps/usr/palm/applications/com.lucariki.musiclite/soloist/run.sh
export SONORA_SOLOIST_LIBRARIES=/media/developer/apps/usr/palm/applications/com.lucariki.musiclite/soloist/rt
