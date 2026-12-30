# Z-Torrent Desktop

GPUI Kit 1.1 frontend for the [Rust engine](../../crates/engine/README.md). The UI runs on the main thread.
A Tokio worker owns the session and publishes snapshots twice per second.

See the [Rust column of the protocol matrix](../../packages/node/docs/bep_support.md) for torrent, tracker and DHT support. The [native session reference](../../native/SESSION.md) describes the engine API. Some options, including BEP 34 DNS tracker preferences, are only available to applications that configure the session directly.

Choose System, English or Russian in Settings → Language. The choice is saved immediately. System follows the OS language with English as fallback and honors `ZT_LANG=ru` or `ZT_LANG=en`.

Run from this directory with Rust 1.101 (pinned locally via rust-toolchain.toml) and a native C/C++ toolchain.

```sh
cargo run --locked
cargo test --locked
```

The test uses loopback sockets with DHT and trackers disabled.
The desktop app uses the engine defaults including DHT and trackers.
For [BEP 45](https://www.bittorrent.org/beps/bep_0045.html), start the app with `ZT_DHT_BIND` set to a comma-separated list of local IPs. Each IP exposes a separate DHT node. The first handles signed subscriptions. Omit the variable to use the default socket.

Enable the local DHT catalog in network settings by selecting 4, 16 or 64 MiB and restarting. It defaults to off. With DHT enabled, peers can see background metadata requests. Open DHT search to see new arrivals, entries added in the last hour and disk usage. Search by title or hash and choose Add to download a result. Eviction in `resume/catalog.db` prioritizes entries with zero reported peers and seeds, then unknown availability, then smaller swarms. Turning the catalog off preserves the file. See [catalog storage and privacy](../../native/SESSION.md#local-dht-catalog).
Adding a file or magnet starts downloading immediately. Completed downloads
continue seeding until paused, removed or the app exits. Removing keeps the payload.
Downloads go to Z-Torrent under the system Downloads directory (fallback home).
Session state lives in z-torrent/resume/session.db under the local application data directory.
The first launch imports legacy session files once and leaves the originals untouched.
Statistics show live speeds for the last minute and cumulative payload traffic since migration.
The global ratio includes removed torrents. Each torrent tracks its own ratio until removal.
Only one instance can own the session. Pending magnet lookups time out after two minutes.

## Platforms

- macOS with Xcode. Run `./bundle-macos.sh debug` for ../../target/debug/Z-Torrent.app
  or `./bundle-macos.sh` for ../../target/release/Z-Torrent.app. Local ad hoc signature only.
- Linux x64 uses GPUI Wayland/X11 and Vulkan. Run `./dist-linux.sh` on Ubuntu
  24.04 with the packages listed in `.github/workflows/desktop-x64.yml`.
- Windows x64 uses the MSVC Rust toolchain, Visual Studio C++ tools, CMake
  and PowerShell 7. Run `./dist-windows.ps1`. Settings registers handlers for
  the current user, then Windows lets the user choose the default app.
  The optional Unix benchmark and WebRTC builds are outside the desktop target.

## Windows and Linux distribution

Install the .NET SDK and `dotnet tool install --global vpk --version 1.3.39-g8d2844f`.
Use the same CLI version as the Velopack Rust dependency. The x64 workflow runs
tests and packages on native runners on pull requests, manual runs and tags named
`desktop-v<version>`. Retrieve the artifacts under target/dist or from Actions.

The Windows installer and Linux AppImage check for updates at launch. An
available update appears above the queue and in settings. The install button
downloads the update and waits for normal shutdown before restarting. The DEB
uses system package management. Installing a standalone DEB does not add an APT
repository. Keep AppImages in a stable writable path for updates and autostart.

To release, verify both installers and test upgrade from the previous version
on disposable accounts. Publish the installers and checksums on the versioned
GitHub release. On the existing public `desktop-updates` release upload each
channel's versioned .nupkg assets **before** its releases.win.json or
releases.linux.json index. Retain the old packages and macOS appcast. Check
the exact filenames and anonymous access. The workflow does not publish by
itself. Version tags also create a draft release containing the installers, update payloads and checksums. The Velopack channel relies on HTTPS and the repository's release
permissions. Sparkle keys do not sign these packages. Configure Windows
Authenticode and protect the release channel before production distribution.

## Connectivity

The desktop client enables TCP and µTP. The footer shows the local listening
port and the size of the DHT routing tables. Neither proves inbound reachability.
Each row separates connected peers from candidate addresses (including stale
addresses and retries). Transfer totals survive restarts. A complete
torrent can be waiting for requests even when discovery is working.

The loopback tests cover a local HTTP tracker as the only source of peers,
and a separate transfer where only the seed knows the downloader address.

### Creating a signed torrent

Click **Create** and select a file or directory, an X.509 certificate (PEM or DER) and its unencrypted RSA private key (PKCS#8 or PKCS#1 PEM). Use a reverse-DNS publisher ID such as `org.example`. Hybrid is the default. A public BEP 39 update URL is optional for hybrid and v1. Keep the key outside the source directory. Choose a new output path. Saving embeds the certificate and a BEP 35 RSA/SHA-256 signature and does not start seeding.

### RSS and torrent updates

Copy a public RSS 2.0 feed URL and click RSS. Choose Download next to an episode to add it. For a torrent with a BEP 39 URL, open Overview and choose Follow updates at the displayed host. That host receives the current torrent hash. RSS items and updates require confirmation by default. For signed BEP 39 subscriptions, compare the displayed SHA-256 certificate fingerprint with the publisher's fingerprint from an independent source before enabling auto-download. See [signature verification and limits](../../native/SESSION.md#torrent-signatures). Unsubscribing keeps existing downloads. See [subscription limits and privacy](../../native/SESSION.md#rss-and-url-subscriptions).

### Interrupted magnet downloads

Direct magnet requests are journaled in session.db during metadata lookup.
After a restart the app retries interrupted lookups for the selected download
directory. Completed, failed and timed-out lookups leave the pending list.
The database may contain private tracker URLs from the original magnet.

### µTP fast start

Enable **µTP fast start** in network settings and restart the app to shorten
initial ACK delays and use more of the send window during MTU discovery.
The option is off by default and requires µTP.

### WebTorrent

New endpoints start with TCP and try µTP after 250 ms if needed.
For ten minutes, reconnects use handshake latency, failures and download speed
to choose the first transport. WebTorrent is enabled
by default and uses only WS/WSS trackers listed in the torrent or magnet.
Disable WebTorrent or trackers in settings and restart to stop signaling.
WebRTC can advertise local and public IPv4 addresses to peers. It queries
`stun:turn.z-torrent.xyz:3478` first and falls back to `stun:stun.cloudflare.com:3478`.
STUN servers see your source IP and port. TURN relaying is off by default.
Set `ZT_ICE_SERVERS` to an empty string for host candidates only, or replace
the defaults with whitespace-separated URLs such as `stun:stun.example.org:3478`
and `turn:user:password@turn.example.org:3478`. URL-encode credentials.

## Preferences

Open Settings from the sidebar or with Cmd+, on macOS and Ctrl+, on Linux.
Changes save immediately to settings.json in the local application data directory.
Accent, the folder for new downloads and global speed limits apply live.
DHT, PEX, trackers, µTP and web seeds take effect on restart. Keep previously
selected folders mounted when restoring the session. Removing a torrent does
not move or delete files.

Use the macOS app bundle for Finder, magnet links and login items.
Keep it at a stable path when registering it. macOS may request approval.
On Linux these controls use XDG autostart and xdg-mime. Forwarding to an
existing process uses XDG_RUNTIME_DIR. Opening a magnet or .torrent starts
the download immediately using the current folder.

### Incoming connections

The default peer port is 63179. A saved port in 1024–65535 applies after
restart. If it is busy, the client tries a temporary port without forwarding.
The optional IPv4 router mapping requests the same external and internal port
for TCP and, when µTP is enabled, UDP. Each protocol tries NAT-PMP then UPnP.
The client renews finite leases and requests removal on graceful shutdown.

The manual TCP check sends the public source address and current port to
https://portcheck.transmissionbt.com. The same button requests the external
IPv4 from https://api.ipify.org without sending it the port. The displayed
IP is an estimate because Transmission only returns the test outcome.
Different routes, including split VPNs, can expose different source addresses.
The result is kept in memory until another check or shutdown.
A separate indicator records non-local incoming BitTorrent handshakes for
TCP and µTP since startup. No incoming traffic is inconclusive.

## macOS distribution

Run `./dist-macos.sh` from desktop. It builds in a temporary staging directory
without replacing a running development app. Find the DMG, ZIP and SHA-256
manifest in `target/dist/Z-Torrent-<version>-macos-<arch>-local/`. The DMG
supports dragging Z-Torrent into Applications. Local builds are ad hoc signed
and have no update feed. GitHub Actions builds these test artifacts on macOS
without signing credentials or publication rights.

### Stable Apple Silicon channel

Use a trusted Apple Silicon release Mac with Xcode, a Developer ID Application
identity and a notarytool Keychain profile. Keep the private keys in Keychain.
The public GitHub Releases URLs in both scripts must be anonymously accessible.
Never reuse the feed for a different CPU architecture.

1. Run `./fetch-sparkle.sh target/sparkle-tools` once. The archive is pinned by
   SHA-256. Run `target/sparkle-tools/bin/generate_keys` once to provision the
   Sparkle signing key. Back it up securely. Keep its public value fixed across
   releases. Do not commit the private key.
2. Increment the numeric major.minor.patch in Cargo.toml, update Cargo.lock,
   test, and tag the reviewed commit as desktop-v<version>. Use a clean checkout
   of this tag with no uncommitted changes.
3. Build with the following environment, substituting your actual values.

```sh
export ZT_IDENTITY='Developer ID Application: NAME (TEAMID)'
export ZT_NOTARY_PROFILE='z-torrent-notary'
export ZT_PUBLIC_KEY='BASE64_PUBLIC_KEY'
./dist-macos.sh
```

The script verifies the local signing key, embeds Sparkle, signs nested helpers
and the host, notarizes and staples the app and DMG, and signs the ZIP update
using generate_appcast. The ZIP is the update payload. Leave the signed files
unchanged. Check that the generated appcast references the intended tag.

4. Publish only after review. From the signed output directory, with the
   version tag already pushed, run the following for the corresponding version.

```sh
gh release upload desktop-v0.1.0 *.zip *.dmg *.sha256
gh release edit desktop-v0.1.0 --draft=false --prerelease=false --latest
```

5. Verify the ZIP URL from appcast.xml downloads anonymously and matches its
   checksum. Publish the feed last. On the first release create the stable
   channel with `gh release create desktop-updates --target desktop-v0.1.0 --latest=false --title 'Desktop updates' --notes 'Sparkle feed' appcast.xml`.
   For subsequent releases use `gh release upload desktop-updates appcast.xml --clobber`
   only after checking the version advances. Keep the previous feed for rollback.
6. On a separate test account install the prior signed build in Applications,
   start a local test transfer, check for updates in settings, accept the
   restart, and verify the new version and restored queue. Automatic checks
   are enabled. Installation requires user confirmation. Local builds require
   one manual installation of a signed release to join the channel.

### Windows preview cross-build

For normal distribution use a native Windows runner with the SDK and fxc.exe.
GPUI 0.3.0 emits empty Direct3D shader files when cross-compiling a debug
binary without GPUI_SHADERS_DIR. Never distribute such a binary.

For an x64 GNU preview with a configured cross-toolchain, run
`python3 windows-preview.py` from desktop, followed by
`cargo --config target/preview.toml build --locked --target x86_64-pc-windows-gnu`.
This scopes a temporary renderer override to that command. It embeds GPUI's
HLSL source and compiles each shader once using D3DCompile on Windows.
Run `python3 windows-preview.py --package` to check the HLSL source and D3DCompile import
before packaging. Include the renderer Apache license with the archive.
On Windows check %LOCALAPPDATA%\\z-torrent\\startup.log for “Window opened”.

## Extensions

Open **Settings → Extensions** to install Transmission or import a local
`.zext`. See [Extension Host setup](../../extensions/README.md) for runtime
assets, permissions and Sonarr/Radarr configuration.
