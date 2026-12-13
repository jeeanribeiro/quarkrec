#!/usr/bin/env bash
set -euo pipefail
stage=$(mktemp -d)
mkdir -p packaging/out "$stage/DEBIAN" "$stage/usr/bin" "$stage/usr/share/applications" "$stage/usr/share/icons/hicolor/scalable/apps"
install -m755 "${1:-target/release/quarkrec}" "$stage/usr/bin/quarkrec"
install -m644 packaging/QuarkRec.desktop "$stage/usr/share/applications/dev.jeanribeiro.QuarkRec.desktop"
install -m644 crates/ui/src/quark.svg "$stage/usr/share/icons/hicolor/scalable/apps/dev.jeanribeiro.QuarkRec.svg"
cat > "$stage/DEBIAN/control" <<'CONTROL'
Package: quarkrec
Version: 2.0.0~alpha1
Architecture: amd64
Section: video
Priority: optional
Maintainer: Jean Ribeiro <contact@jeanribeiro.dev>
Depends: libc6 (>= 2.39), libfontconfig1, libxkbcommon0, libx11-6, libwayland-client0, libxdo3, libgstreamer1.0-0 (>= 1.24), gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-libav, gstreamer1.0-pipewire, gstreamer1.0-pulseaudio, gstreamer1.0-x, xdg-desktop-portal, xdg-utils
Recommends: gstreamer1.0-plugins-ugly, pipewire-pulse
Suggests: ffmpeg
Description: Lightweight desktop screen recorder with local MP4 output
 Capture a display, window or region on Linux with microphone and desktop audio.
CONTROL
dpkg-deb --root-owner-group --build "$stage" packaging/out/QuarkRec-amd64.deb
(cd packaging/out && sha256sum *.deb > SHA256SUMS.txt)
