#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
[[ $(uname -sm) == 'Linux x86_64' ]]
cargo build --release --locked
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out="$PWD/target/dist/linux-x64"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out" "$work/app"
install -m755 ../../target/release/z-torrent-desktop "$work/app/z-torrent-desktop"
install -m644 icons/app.png "$work/app.png"
cd "$work"
vpk pack -u ZTorrent -v "$version" -p app -e z-torrent-desktop --packTitle Z-Torrent --icon app.png -o "$out"
compgen -G "$out/*.AppImage" >/dev/null
mkdir -p pkg/DEBIAN pkg/usr/bin pkg/usr/share/applications debian
cp app/z-torrent-desktop pkg/usr/bin/
install -Dm644 app.png pkg/usr/share/icons/hicolor/512x512/apps/dev.dskr.z-torrent.png
cat >pkg/usr/share/applications/dev.dskr.z-torrent.desktop <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Z-Torrent
Icon=dev.dskr.z-torrent
Exec=/usr/bin/z-torrent-desktop %U
Terminal=false
Categories=Network;FileTransfer;P2P;
MimeType=application/x-bittorrent;x-scheme-handler/magnet;
ENTRY
desktop-file-validate pkg/usr/share/applications/*.desktop
cat > debian/control <<CONTROL
Source: z-torrent
Section: net
Priority: optional
Maintainer: Z-Torrent <skrylnikovd@ya.ru>

Package: z-torrent
Architecture: amd64
Description: Z-Torrent desktop BitTorrent client
CONTROL
deps=$(dpkg-shlibdeps -O pkg/usr/bin/z-torrent-desktop | sed -n 's/^shlibs:Depends=//p')
test -n "$deps"
cat > pkg/DEBIAN/control <<CONTROL
Package: z-torrent
Version: $version
Architecture: amd64
Maintainer: Z-Torrent <skrylnikovd@ya.ru>
Depends: ca-certificates, $deps, xdg-utils, libvulkan1, libxkbcommon-x11-0, libwayland-client0
Recommends: iproute2
Description: Z-Torrent desktop BitTorrent client
CONTROL
deb="$out/z-torrent_${version}_amd64.deb"
dpkg-deb --root-owner-group --build pkg "$deb"
dpkg-deb --info "$deb"
cd "$out"
sha256sum *.AppImage *.deb *.nupkg > SHA256SUMS-linux
