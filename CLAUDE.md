# CLAUDE.md — Deezer TUI Player

## Overview

Self-contained Deezer player in terminal. Rust, ~5-8 MB RAM, single binary ~5 MB. No external media player (no mpv/vlc/ffmpeg). Pure-Rust decoding (`symphonia`, MP3 + FLAC), no system codecs.

## Architecture

Cargo workspace, 2 crates:
- `crates/deezer-core` — lib, all business logic. `api/` (private API client: `auth`, `gateway` = gw-light.php, `media` = get_url, `models` = serde types), `decrypt.rs`, `player/` (`engine` rodio playback + queue, `eq` 10-band biquad EQ as rodio `Source` wrapper, `flac` seekable decoder, `stream` progressive download + decrypt backed by anonymous cache file, `state`), `offline.rs` (downloaded tracks index; audio files it does not list pruned at daemon start and on logout), `config.rs`.
- `crates/deezer-tui` — binary, rendering + input only. `main` (fork daemon/client), `daemon`, `client`, `protocol` (IPC), `ui/` (ratatui), `theme`, `i18n`, `web_login`, `mpris` (Linux D-Bus), `release_notes`, `self_update` (GitHub release check + install; `self-update` cargo feature, default on, off for distro packages: `docs/PACKAGING.md`), `favorites_cache`, `terminal_text` (sanitize untrusted metadata), `completions`. Album/artist art via `ratatui-image` (Sixel, Kitty, iTerm2, halfblocks).

**Rule: `deezer-core` NEVER depends on any TUI/UI crate.** Clean async API any frontend (TUI, GUI, web, CLI) can consume → swap frontend (egui, iced, tauri) without touching audio/API, unit-test logic without UI.

**Rule: `deezer-tui` depends on `deezer-core`, rendering + input only.**

## Deezer API

Public API = 30s previews only. Full tracks via **private/undocumented API** (same as web player).

### Auth

3 methods:
1. **ARL token** — 192-char cookie from logged-in browser session
2. **Email/password** — MD5 hash + auth hash → ARL
3. **Web browser login** — opens deezer.com, intercepts ARL via URI handler (`web_login.rs`)

Flow: ARL cookie on `.deezer.com` → `deezer.getUserData` → `api_token` (checkForm) + `license_token`, needed for all later calls.

### Streaming pipeline

```
1. song.getData(SNG_ID)        → TRACK_TOKEN, MD5_ORIGIN, metadata
2. media.deezer.com/v1/get_url → CDN streaming URL
   POST { license_token, track_tokens[], format: "MP3_128"|"MP3_320"|"FLAC" }
3. HTTP GET CDN URL             → encrypted audio stream
4. Blowfish CBC stripe decrypt  → raw audio (MP3 or FLAC)
5. symphonia decode             → PCM samples
6. rodio/cpal output            → speakers
```

### Quality

MP3_128 (free) / MP3_320 (Premium) / FLAC ~1411 kbps (HiFi / Premium+). Fallback: FLAC → MP3_320 → MP3_128 → MP3_64.

### Encryption (Blowfish CBC stripe)

Weak custom encryption, not DRM:
- Blowfish CBC, fixed IV `\x00\x01\x02\x03\x04\x05\x06\x07`
- Only every 3rd 2048-byte block encrypted (blocks 0, 3, 6, 9…)
- Per-track key: `MD5(track_id)` XOR master secret (16 bytes)
- Crates: `blowfish`, `cbc`, `md-5`

### Master key — extracted at runtime, NEVER hardcode

`deezer-core/src/decrypt.rs::fetch_master_key()`:
1. Fetch `https://www.deezer.com/en/channels/explore/`
2. Regex-extract `app-web*.js` bundle URL
3. In JS, find two 8-byte URL-encoded hex arrays:
   - First half: `0x61%2C(0x[0-9a-f]{2}%2C){6}0x67`
   - Second half: `0x31%2C(0x[0-9a-f]{2}%2C){6}0x34`
4. Parse each half, reverse byte order, interleave: `a[0],b[0],a[1],b[1],...`
5. Validate MD5: `7ebf40da848f4a0fb3cc56ddbe6c2d09`

## Daemon / Client

- Startup: first invocation `main.rs` `fork()` → child = daemon, parent = TUI client. Later invocations: existing `daemon.sock` → connect as client. `-q` / `--quit` → `Shutdown` to daemon.
- IPC (`protocol.rs`): Unix socket `<config_dir>/daemon.sock`, line-delimited JSON. Client → daemon: `Command` enum. Daemon → client: `ServerMessage::Snapshot(DaemonSnapshot)`, full state after every command + periodic ticks. All snapshot fields `#[serde(default)]` (forward/backward compat).
- Daemon loop: `tokio::select!` over client accept, client commands, async results (`tokio::spawn` tasks → `mpsc::unbounded_channel`: login, search, track ready…), tick (position, auto-advance).
- `PlayerEngine` stays on daemon main thread (rodio/cpal `!Send`). Audio fetched + decrypted in background, played on main thread.
- Client: ratatui rendering, keyboard input, `ViewState` built from snapshot.

## Platforms

rodio → cpal → OS audio. Linux: ALSA (`libasound2`). macOS: CoreAudio. Windows: no native support (Unix sockets, `fork()`, `libc`) → WSL2 + Linux binary, audio via WSLg/PulseAudio, `libasound2` in WSL.

## UI

- Tabs (`ActiveTab`): Search, Favorites, Explore, Downloads. Player bar always visible at bottom. `h`/`l` switch category:
  - Search: All, Tracks, Artists, Albums, Playlists, Podcasts, Episodes, Profiles
  - Favorites: Recently Played, Tracks, Artists, Albums, Playlists, Following
  - Explore: Moods, Categories, Radios, Discovery (new releases scraped from public `deezer.com/en/channels/*` pages, `api/releases.rs`, genre id → slug in `GENRE_CHANNELS`; feed reused 4 h, re-selecting Discovery reloads it)
- Login screen when no credentials: pixel-art logo, ARL or email/password, `w` = web login. Deezer Family admin ARL → profile picker; choice in `config.family_profile_id`, profile JWT via `auth.deezer.com/login/arl` with `account_id`. Profile list fetched at login, before the profile switch; Settings → Change profile (`SwitchFamilyProfile`) only with ≥2 selectable profiles (`family_switchable`), re-logs without profile; picker `Esc` → back to `family_profile_previous`, else Logout. Test without admin account: debug build + `DEEZER_TUI_FAKE_FAMILY=N` (`docs/TESTING.md`).
- Overlays: context menu, queue, album / artist / playlist / genre detail, help, settings (themes), equalizer, info.
- Info modal opens by itself on first launch of new version, with release notes since last version used (`release_notes.rs`: CHANGELOG embedded via `include_str!`, last version in `<config_dir>/last_version`).
- Shortcuts: user list in README `## Useful shortcuts` + help overlay `ui/popup.rs::draw_help_overlay`. Key handling in `client.rs` `handle_*_key` fns (`handle_main_key`, `handle_overlay_key`, one per detail view) — check there for conflicts before adding a key.

## Reference Projects

- **[pleezer](https://github.com/roderickvd/pleezer)** — Rust headless Deezer Connect player. Study `decrypt`, `track`, `player` modules.
- **[deezer_downloader](https://github.com/zggff/deezer_downloader)** — simpler Rust crate, download + decrypt.
- **[deemix](https://gitlab.com/deemix)** — Python, well-documented private API usage.
- **[dzr](https://github.com/yne/dzr)** — Shell/JS CLI player, good API reference.

## Development Guidelines

- Rust edition 2021, MSRV 1.90+
- Errors: `thiserror` in lib, `anyhow` in binary
- Logs: `tracing` — daemon `/tmp/deezer-daemon.log`, client `/tmp/deezer-tui.log` (`RUST_LOG=debug`)
- Tests: unit tests in-module (`mod tests`). Dev builds, Family simulation, live tests: `docs/TESTING.md`
- CI: **CircleCI** — Linux x86_64, Linux aarch64, macOS universal (no Windows build)
- Lint: `clippy` pedantic. Format: `rustfmt` default, `.githooks/pre-commit` auto-formats staged `.rs`
- Config: JSON in XDG config dir (`~/.config/deezer-tui/config.json` on Linux)
- Proxies: reqwest system proxy, `HTTP(S)_PROXY` / `ALL_PROXY` / `NO_PROXY` (`socks` feature → `socks5://`, `socks5h://`), read when the daemon starts. Never `.no_proxy()` a client

## Build & Verify

After code changes **always**:

```bash
cargo fmt && cargo build --release
```

CI rejects unformatted code. `cargo clippy -- -D warnings` for lint when relevant.

## Release Routine

Release with **`./release.sh X.Y.Z`** only — never bump version, write version header or tag by hand. Script bumps workspace version (`Cargo.toml` + `Cargo.lock`), renames `## [Unreleased]` → `## [X.Y.Z] - YYYY-MM-DD` in `CHANGELOG.md`, commits `Release vX.Y.Z`, tags, pushes `main` + tags (CircleCI then builds + publishes binaries).

Before running:
1. `[Unreleased]` in `CHANGELOG.md` holds release entries, under `### Added`, `### Changed`, `### Fixed`, `### Removed`
2. `cargo fmt && cargo build --release`
3. Scraping still works (Discovery + genre new releases, network): `cargo test -p deezer-core channel_pages_still_list_new_releases -- --ignored --nocapture`. Other ignored tests need an ARL.
4. **Commit** everything for release, `CHANGELOG.md` included: script stashes uncommitted tracked changes → left out of release commit

## Changelog

Features/fixes (not during release): brief entry under `[Unreleased]` in `CHANGELOG.md` (create section if last release consumed it).

**Style — concise, user side.** Entries shown to users in info modal after upgrade:
- One short line per entry: what user sees or can do, key if any. No implementation details (internals, files, causes, mechanisms).
- Fixes: symptom gone, not why.
- Examples: ``- Playlist sorting (`o`): Default / Recently added / Title / Artist / Album / Duration`` — ``- Settings changed in the TUI no longer revert after a volume change``
