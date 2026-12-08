#!/bin/sh
# Builds dist/thrum_<version>_<arch>.deb from a release build. Needs cargo and dpkg-deb.
#
#   /usr/bin/thrum                            the program (one file; fonts and icons built in)
#   /usr/share/applications/                  the menu entry
#   /usr/share/icons/hicolor/                 the app icon
set -e

ROOT="$(cd "$(dirname "$0")" && pwd)"
PKG=thrum
APP_ID=io.github.webhookstudios.Thrum
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1 | sed 's/-/~/')"
ARCH="$(dpkg --print-architecture)"

if ! pkg-config --exists alsa 2>/dev/null && [ -d "$ROOT/.devshim/lib/pkgconfig" ]; then
    export PKG_CONFIG_PATH="$ROOT/.devshim/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
fi

cargo build --release -p thrum --manifest-path "$ROOT/Cargo.toml"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
install -d "$STAGE/DEBIAN" "$STAGE/usr/bin" "$STAGE/usr/share/applications" \
    "$STAGE/usr/share/icons/hicolor/scalable/apps" "$STAGE/usr/share/icons/hicolor/256x256/apps" \
    "$STAGE/usr/share/doc/$PKG"
install -m 755 "$ROOT/target/release/thrum" "$STAGE/usr/bin/thrum"
install -m 644 "$ROOT/packaging/linux/$APP_ID.desktop" "$STAGE/usr/share/applications/"
install -m 644 "$ROOT/packaging/linux/$APP_ID.svg" "$STAGE/usr/share/icons/hicolor/scalable/apps/"
install -m 644 "$ROOT/app/assets/thrum-256.png" "$STAGE/usr/share/icons/hicolor/256x256/apps/$APP_ID.png"

cat > "$STAGE/usr/share/doc/$PKG/copyright" <<EOT
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Thrum
Source: https://github.com/webhookstudios/thrum

Files: *
Copyright: $(date +%Y) webhookstudios
License: MIT
 On Debian systems, the full text of the MIT license is included in the source repository.

Files: fonts (built into the program)
Copyright: 2023 The Young Serif Project Authors; 2015 The Public Sans Project Authors
License: OFL-1.1

Files: libraries (built into the program)
Copyright: their authors
License: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause
 Thrum's Legal & Privacy window (Credits) lists them.
EOT
chmod 644 "$STAGE/usr/share/doc/$PKG/copyright"

GLIBC="$(objdump -T "$STAGE/usr/bin/thrum" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -1)"
cat > "$STAGE/DEBIAN/control" <<EOT
Package: $PKG
Version: $VERSION
Architecture: $ARCH
Maintainer: webhookstudios <354619278+webhookstudios@users.noreply.github.com>
Installed-Size: $(du -sk "$STAGE/usr" | cut -f1)
Depends: libc6 (>= $GLIBC), libgcc-s1, libegl1, libxkbcommon0, libwayland-client0 | libx11-xcb1, libasound2t64 | libasound2
Recommends: xdg-desktop-portal, ffmpeg
Section: sound
Priority: optional
Homepage: https://webhookstudioapps.netlify.app
Description: Multi-track audio recording and editing studio
 Thrum records, cleans up, and edits sound on your own computer.
 Arrange multi-track sessions with crisp waveform and spectrogram
 views, remove room noise and power-line hum, level voices, shape
 tone with EQ, echo, and reverb, and export to WAV, FLAC, OGG, or MP3.
 .
 Part of the Sedge family of webhookstudios apps.
EOT

mkdir -p "$ROOT/dist"
OUT="$ROOT/dist/${PKG}_${VERSION}_${ARCH}.deb"
dpkg-deb --root-owner-group --build "$STAGE" "$OUT" >/dev/null
echo "Built $OUT"
