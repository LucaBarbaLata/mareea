. "$HOME/.cargo/env"
. "$HOME/.venvs/zig/bin/activate"
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_SYSROOT_DIR=$HOME/webos-sysroot
export PKG_CONFIG_LIBDIR=$HOME/webos-sysroot/usr/lib/pkgconfig
# Soloist (armhf) runs on the TV through its own runtime, which Mareea carries.
# Only a default: bin/start.sh and bin/cli.sh set both when sonorad runs.
export SONORA_SOLOIST_LOADER=/media/developer/apps/usr/palm/applications/com.lucariki.mareea/soloist/run.sh
export SONORA_SOLOIST_LIBRARIES=/media/developer/apps/usr/palm/applications/com.lucariki.mareea/soloist/rt
