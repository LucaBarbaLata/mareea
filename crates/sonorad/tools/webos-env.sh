. "$HOME/.cargo/env"
. "$HOME/.venvs/zig/bin/activate"
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_SYSROOT_DIR=$HOME/webos-sysroot
export PKG_CONFIG_LIBDIR=$HOME/webos-sysroot/usr/lib/pkgconfig
# Soloist (armhf) runs on the TV through its own runtime; see crates/sonorad/CLAUDE.md
export SONORA_SOLOIST_LOADER=/media/developer/sonorad/soloist/run.sh
export SONORA_SOLOIST_LIBRARIES=/media/developer/sonorad/soloist/rt
