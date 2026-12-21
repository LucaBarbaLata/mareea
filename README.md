# Mareea's lossless add-on, version 1

What Spotify's Soloist needs to run on a soft-float LG TV. Mareea fetches it when lossless is switched on; nothing here
is Spotify's.

The files in `rt/` and `pa/` are unchanged from these Ubuntu 24.04 (noble) armhf packages, whose sources Ubuntu keeps under the
links. `shim/libpulse-real.so.0` is libpulse0's library with its soname changed, and `shim/libpulse.so.0` is built from
[volshim.c](https://github.com/LucaBarbaLata/mareea/blob/main/crates/sonorad/tools/soloist/volshim.c) (GPL-3.0-or-later). The
packages' licences are in `licenses/` on the branch this comes from.

| Package | Version | Source |
| --- | --- | --- |
| libapparmor1 | 4.0.1really4.0.1-0ubuntu0.24.04.9 | [apparmor](https://launchpad.net/ubuntu/+source/apparmor) |
| libasyncns0 | 0.8-6build4 | [libasyncns](https://launchpad.net/ubuntu/+source/libasyncns) |
| libatomic1 | 14.2.0-4ubuntu2~24.04.1 | [gcc-14](https://launchpad.net/ubuntu/+source/gcc-14) |
| libbsd0 | 0.12.1-1build1.1 | [libbsd](https://launchpad.net/ubuntu/+source/libbsd) |
| libc6 | 2.39-0ubuntu8.12 | [glibc](https://launchpad.net/ubuntu/+source/glibc) |
| libcap2 | 1:2.66-5ubuntu2.4 | [libcap2](https://launchpad.net/ubuntu/+source/libcap2) |
| libcom-err2 | 1.47.0-2.4~exp1ubuntu4.1 | [e2fsprogs](https://launchpad.net/ubuntu/+source/e2fsprogs) |
| libdbus-1-3 | 1.14.10-4ubuntu4.1 | [dbus](https://launchpad.net/ubuntu/+source/dbus) |
| libflac12t64 | 1.4.3+ds-2.1ubuntu2 | [flac](https://launchpad.net/ubuntu/+source/flac) |
| libgcrypt20 | 1.10.3-2ubuntu0.2 | [libgcrypt20](https://launchpad.net/ubuntu/+source/libgcrypt20) |
| libgomp1 | 14.2.0-4ubuntu2~24.04.1 | [gcc-14](https://launchpad.net/ubuntu/+source/gcc-14) |
| libgpg-error0 | 1.47-3build2.1 | [libgpg-error](https://launchpad.net/ubuntu/+source/libgpg-error) |
| libgssapi-krb5-2 | 1.20.1-6ubuntu2.12 | [krb5](https://launchpad.net/ubuntu/+source/krb5) |
| libk5crypto3 | 1.20.1-6ubuntu2.12 | [krb5](https://launchpad.net/ubuntu/+source/krb5) |
| libkeyutils1 | 1.6.3-3build1 | [keyutils](https://launchpad.net/ubuntu/+source/keyutils) |
| libkrb5-3 | 1.20.1-6ubuntu2.12 | [krb5](https://launchpad.net/ubuntu/+source/krb5) |
| libkrb5support0 | 1.20.1-6ubuntu2.12 | [krb5](https://launchpad.net/ubuntu/+source/krb5) |
| libltdl7 | 2.4.7-7build1 | [libtool](https://launchpad.net/ubuntu/+source/libtool) |
| liblz4-1 | 1.9.4-1build1.1 | [lz4](https://launchpad.net/ubuntu/+source/lz4) |
| liblzma5 | 5.6.1+really5.4.5-1ubuntu0.4 | [xz-utils](https://launchpad.net/ubuntu/+source/xz-utils) |
| libmd0 | 1.1.0-2build1.1 | [libmd](https://launchpad.net/ubuntu/+source/libmd) |
| libmp3lame0 | 3.100-6build1 | [lame](https://launchpad.net/ubuntu/+source/lame) |
| libmpg123-0t64 | 1.32.5-1ubuntu1.1 | [mpg123](https://launchpad.net/ubuntu/+source/mpg123) |
| libnsl2 | 1.3.0-3build3 | [libnsl](https://launchpad.net/ubuntu/+source/libnsl) |
| libogg0 | 1.3.5-3build1 | [libogg](https://launchpad.net/ubuntu/+source/libogg) |
| libopus0 | 1.4-1build1 | [opus](https://launchpad.net/ubuntu/+source/opus) |
| liborc-0.4-0t64 | 1:0.4.38-1ubuntu0.1 | [orc](https://launchpad.net/ubuntu/+source/orc) |
| libpulse0 | 1:16.1+dfsg1-2ubuntu10.1 | [pulseaudio](https://launchpad.net/ubuntu/+source/pulseaudio) |
| libsndfile1 | 1.2.2-1ubuntu5.24.04.1 | [libsndfile](https://launchpad.net/ubuntu/+source/libsndfile) |
| libsoxr0 | 0.1.3-4build3 | [libsoxr](https://launchpad.net/ubuntu/+source/libsoxr) |
| libspeexdsp1 | 1.2.1-1ubuntu3 | [speexdsp](https://launchpad.net/ubuntu/+source/speexdsp) |
| libsystemd0 | 255.4-1ubuntu8.19 | [systemd](https://launchpad.net/ubuntu/+source/systemd) |
| libtdb1 | 1.4.10-1build1 | [tdb](https://launchpad.net/ubuntu/+source/tdb) |
| libtirpc3t64 | 1.3.4+ds-1.1build1 | [libtirpc](https://launchpad.net/ubuntu/+source/libtirpc) |
| libvorbis0a | 1.3.7-1build3 | [libvorbis](https://launchpad.net/ubuntu/+source/libvorbis) |
| libvorbisenc2 | 1.3.7-1build3 | [libvorbis](https://launchpad.net/ubuntu/+source/libvorbis) |
| libwrap0 | 7.6.q-33 | [tcp-wrappers](https://launchpad.net/ubuntu/+source/tcp-wrappers) |
| libx11-6 | 2:1.8.7-1ubuntu0.1 | [libx11](https://launchpad.net/ubuntu/+source/libx11) |
| libx11-xcb1 | 2:1.8.7-1ubuntu0.1 | [libx11](https://launchpad.net/ubuntu/+source/libx11) |
| libxau6 | 1:1.0.9-1build6 | [libxau](https://launchpad.net/ubuntu/+source/libxau) |
| libxcb1 | 1.15-1ubuntu2 | [libxcb](https://launchpad.net/ubuntu/+source/libxcb) |
| libxdmcp6 | 1:1.1.3-0ubuntu6 | [libxdmcp](https://launchpad.net/ubuntu/+source/libxdmcp) |
| libzstd1 | 1.5.5+dfsg2-2build1.1 | [libzstd](https://launchpad.net/ubuntu/+source/libzstd) |
| pulseaudio | 1:16.1+dfsg1-2ubuntu10.1 | [pulseaudio](https://launchpad.net/ubuntu/+source/pulseaudio) |
| pulseaudio-utils | 1:16.1+dfsg1-2ubuntu10.1 | [pulseaudio](https://launchpad.net/ubuntu/+source/pulseaudio) |
