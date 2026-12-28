**Language / 语言**: [简体中文](README.md) | [English](README.en.md)

# RGmusic 🎵

A native desktop music player built entirely in **Rust + GPUI** — no WebView, no Node toolchain. The playback engine, business core, and UI are all Rust. The shipping release currently targets **Windows x64**, with an overall platform scope of **Windows + Linux** (Linux packaging is planned under P8; macOS is out of scope).

![Release](https://img.shields.io/badge/release-v0.7.0-f0a24a) ![Rust](https://img.shields.io/badge/Rust-1.87%2B-DEA584?logo=rust&logoColor=white) ![GPUI](https://img.shields.io/badge/GPUI-0.3-9CA2F3) ![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux-0078D6) ![License](https://img.shields.io/badge/license-Apache--2.0-blue)

![RGmusic UI Themes Showcase](docs/images/themes-showcase-en.webp)

## ✨ Features

![RGmusic Core Capabilities Overview](docs/images/features-overview-en.png)

| Area | Highlights |
| --- | --- |
| **Pure-Rust Playback Engine** | Zero-FFmpeg decoding via `symphonia` (MP3 / FLAC / WAV / OGG / M4A / AAC / ALAC and fMP4 containers), `O(1)` seeking, seamless local track preloading, 10-band EQ + anti-clipping + WSOLA pitch-preserving speed, **ReplayGain loudness normalization**, hot-swappable output devices, and **Windows WASAPI Exclusive passthrough** |
| **Multi-Source Library** | Local library (`rayon` parallel incremental scan, folder watcher, built-in tag editor); NetEase / QQ Music / Kugou (search, charts, per-source quality, playback, QR login; NetEase also daily recommendations); Navidrome (connect, search, play, lyrics); WebDAV (multi-server, Basic/Digest auth, directory browsing, streaming cache playback, sidecar lyrics & covers, download-to-library); custom direct-URL sources and downloads for supported online sources |
| **Word-Synced & Desktop Lyrics** | `.lrc` / embedded tags / `yrc` / `QRC` / `KRC` karaoke, official bilingual translations, auto matching for local tracks; **Now Playing page, Floating Desktop Overlay, Windows Direct2D Taskbar Lyrics** |
| **Themes & Skins** | **Three UI Themes** (Standard / Skeuomorphic / Liquid Glass) × Light & Dark, custom accent color, **15 built-in skin artworks** (including 36-band FFT Vinyl) + custom image skins, skin opacity & audio-reactivity toggle |
| **OS Integration & Security** | Windows SMTC / native `RegisterHotKey` global shortcuts (rebindable via key recording in Settings) / system tray / single-instance guard; OS keyring credential storage; **SHA-256 + Ed25519 (`.sig`) verified auto-updater** |

<details>
<summary><b>Expand shortcuts & implementation notes</b></summary>

### Shortcuts
- **In-App**: `Space` Play/Pause, `Ctrl + ←/→` Prev/Next, `Ctrl + ↑/↓` Volume, `Ctrl + F` Focus Search, `Ctrl + T` Toggle theme, `Ctrl + ,` Open settings, `Esc` Close overlays, `Ctrl + Q` Quit.
- **Windows Global Hotkeys**: Native Win32 `RegisterHotKey`; default bindings (`Ctrl+Alt+P` Play/Pause, `Ctrl+Alt+←/→` Prev/Next, `Ctrl+Alt+↑/↓` Volume, `Ctrl+Alt+L` Desktop lyrics, `Ctrl+Alt+H` Like) are registered at startup and work while the main window is hidden to tray. Rebinding and reset-to-default are available in Settings via interactive key recording (OS hotkey capture is temporarily released while recording).

### Sources & Updates
- **NetEase / QQ Music / Kugou (current UI)**: Online keyword search, charts, playback, and per-source quality respecting account entitlements; app QR sign-in is available for all three sources, and QQ Music also supports WeChat QR sign-in. Live suggestions, artist/album/playlist details, personal FM, user playlists and playlist import are also wired in the UI.
- **Navidrome & Custom Direct URLs (current UI)**: Navidrome supports server connect/credential storage/forget server, search, album and full-library browsing, playback and lyrics. Custom HTTP/HTTPS audio direct URLs can be added and managed as URL sources for immediate playback or saving to a list.
- **WebDAV Cloud Drive / NAS Music (current UI)**: Configure multiple standard WebDAV servers (e.g. Jianguoyun, Nextcloud, Synology NAS) with Basic or Digest (MD5 / MD5-sess / SHA-256) authentication. Passwords are stored in the OS credential manager (falling back to in-session memory if unavailable); only non-sensitive server metadata is persisted in SQLite. Includes directory browsing with root/up navigation, a 30-second listing cache and HTTP 429 rate-limit notices, streaming play-while-downloading with sequential directory playback, sidecar `.lrc` lyrics (UTF-8 / GB18030), local caching of `cover.jpg`-style folder covers, and authenticated downloads into the library (with tag/cover/lyric embedding and bps bitrate metadata). Redirects (up to 6 hops) preserve the original PROPFIND method and body, keep `Authorization` on same-origin hops, and strip it on cross-origin hops; URLs use single percent-encoding throughout.
- **Local Library**: SQLite WAL, `mtime`/`size` incremental scan, live folder watcher, embedded tag editing, deduplicated cover cache.
- **Downloads & Settings (current UI)**: Single-track downloads for NetEase/QQ/Kugou, choosing/opening the download folder and batch playlist downloads are supported and listed in the Downloads page (Navidrome in-app download is unsupported). Settings cover themes/skins, quality, WASAPI exclusive mode and output device, close behavior, auto-update, taskbar lyrics, cache clearing plus cache directory/limit, global hotkey rebinding and sleep timer.

> See [docs/P5-API-MAPPING.md](docs/P5-API-MAPPING.md) for the generated per-API state of the core layer versus the current GPUI UI (`python3 scripts/gen_p5_api_mapping.py`). It separates UI-wired APIs, equivalent entry points, legacy-only APIs and real gaps; online cover fetching and palette extraction are intentionally out of scope.
- **Verified Updates**: Default update repo is `sqrsus/RGmusic`, overridable via `RGMUSIC_UPDATE_REPO` (`owner/name`).

</details>

## 🏗️ Architecture

![RGmusic GPUI Architecture](docs/images/architecture-en.png)

**Why GPUI**: A pure-Rust Cargo Workspace (`rgmusic-core` business core + `rgmusic-platform` OS adapters + `rgmusic-app` GPUI UI) rendering directly through DirectX 11, with no WebView2 / Chromium / Node runtime.

<details>
<summary><b>Expand project directory structure</b></summary>

```text
├── Cargo.toml / Cargo.lock       # Workspace manifest & lockfile
├── crates/
│   ├── rgmusic-core/           # UI-agnostic core
│   │   ├── src/api/              #   Stable API surface for the UI
│   │   ├── src/engine/           #   Playback core, output hot-swap, WASAPI exclusive, stream cache
│   │   ├── src/eq/               #   10-band EQ, anti-clip, loudness leveling, WSOLA
│   │   ├── src/db/               #   SQLite WAL (tracks / playlists / online / settings)
│   │   ├── src/library/          #   Local scanner, tags & covers
│   │   ├── src/netease/ qq/ kugou/ navidrome.rs
│   │   ├── src/updater.rs        #   GitHub Release updater & Ed25519 verification
│   │   └── examples/asset_signer.rs  # Offline .sig signer
│   ├── rgmusic-platform/       # Tray, hotkeys, SMTC, single instance, taskbar lyrics
│   └── rgmusic-app/            # GPUI desktop shell & UI
│       ├── assets/               #   Built-in skin artworks & installer icon
│       ├── shaders/              #   Precompiled GPUI shaders (.cso)
│       └── src/                  #   MainWindow, theme/skins, texture cache, CoreService, settings
├── docs/                         # Migration plan, API mapping & showcase images
├── installer/                    # Windows Inno Setup script, build script & release notes
└── .github/workflows/            # CI (Windows / Linux Cargo checks) & Release (Windows draft build)
```

</details>

## 📦 Download & Install

Head to [Releases](https://github.com/sqrsus/RGmusic/releases/latest) (see [DOWNLOAD.en.md](DOWNLOAD.en.md)):

| Platform | Architecture / Notes | Installer Filename | Auto-Update |
| --- | --- | --- | --- |
| **Windows** | 10 / 11 x64 (Inno Setup installer) | `RGmusic_<version>_x64-setup.exe` | ✅ Verified silent upgrade |

> Platform scope is Windows + Linux. Windows is the current release and functional-closure platform; Linux window, desktop lyrics and packaging work is tracked under P8 in `docs/GPUI-MIGRATION-PLAN.md` (Linux only, no macOS). CI currently verifies compilation and unit tests on Windows and Linux.

## 🚀 Development & Build

Requirements: Rust **1.87+** (latest stable). On native Windows builds, MinGW `windres` embeds the icon and PE version resource; if unavailable, resource embedding is skipped automatically.

```bash
cargo test --workspace --locked                       # Full unit test suite (matches CI)
cargo run -p rgmusic-app -- --demo                  # Offline fixture preview
cargo build -p rgmusic-app --release --locked       # Release build (target/release/rgmusic.exe)
```

Windows installer and offline signature (requires [Inno Setup 6](https://jrsoftware.org/isinfo.php)):

```powershell
powershell -ExecutionPolicy Bypass -File installer\build.ps1
```

Outputs the installer and `.sig` to `installer/output/`; pass `-SkipBuild` to repackage. Pushing a `v<version>` tag triggers `release.yml` to build the Windows installer into a draft Release; the maintainer signs it offline with `installer/signing.key` before publishing.

> Rust tests marked `#[ignore]` require network access or local app data and are skipped by default.

## ⚖️ Sources & Copyright

NetEase Cloud Music, QQ Music, and Kugou integrations access each platform solely using your own account according to your existing entitlements, and **contain no features to bypass VIP or copyright restrictions**. Please support licensed music.

## 📌 Roadmap

- [x] Windows functional closure (Stage A): QQ Music WeChat QR sign-in, custom skin image cleanup and opacity, API mapping governance, removal of unplanned online cover/palette APIs
- [ ] Close real gaps (only entries marked `真实缺口` in `docs/P5-API-MAPPING.md`: Linux menu-bar lyrics and a fullscreen toggle)
- [ ] Windows real-machine / release-candidate verification and Inno Setup install/upgrade walkthrough (Stage B, deferred)
- [ ] Linux windows, desktop lyrics & packaging (P8, Linux only; no macOS)
- [x] Three UI themes and 15 built-in skin artworks (P6)
- [x] Full GPUI migration and Windows Cargo / Inno Setup release pipeline (P7)

## 📄 License

Released under the [Apache-2.0](LICENSE) license.

`crates/rgmusic-core/src/qrc.rs` (QQ QRC encrypted lyrics decoder) is adapted from the open-source [navidrome-lyrics-plugin](https://github.com/J0R6IT0/navidrome-lyrics-plugin) (MIT), integrated under Apache-2.0 while preserving the original copyright header.
