# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

### Fixed
- Moods no longer stop playing or fail to load with "jwt token is not valid anymore" after the app has been running for a while

## [2.0.0] - 2026-12-19

### Added
- **Modern** layout adapted to small and large terminal windows, with a collapsible sidebar (`Tab` to focus or open, `Ctrl+B` to pin/collapse on wide windows), live cover art thumbnail, compact search/filter bars, and a docked waiting list on wide screens (`w`)
- Switch back to the **Classic** tab layout anytime in Settings (`Ctrl+O`) → Layout
- Reopening the window keeps your place: sub-tabs, cursors, filters, and search text
- Quick-jump command palette (`Ctrl+P`): fuzzy search across sections, playlists, and quick actions in both Modern and Classic layouts
- Seasonal Christmas snowfall in the central background during December (automatically off on January 1st; toggleable in Settings)

### Fixed
- Renew expired Deezer gateway session tokens automatically instead of returning empty album/artist/category track lists and playlist errors after hours of uptime (#47)
- Clarify the message shown when detaching to background (`Ctrl+C` / `Ctrl+Z`) so `Ctrl+Q` and `deezer-tui -q` are easy to discover (#46)

## [1.22.0] - 2026-12-06

### Added
- Deezer Family: choose a profile after login, remembered across launches; switch it from Settings (`ctrl+o`) → Change profile. Only for family account admin.
- Explore > Discovery: Deezer's new album releases, newest first (`x` for the album menu)
- Category pages: New releases tab
- `m Mix` in the player bar (or `m`, also in album / playlist / queue views): mix inspired by the focused track, or the playing one when no track is focused
- HTTP and SOCKS5 proxies, through the `HTTPS_PROXY` or `ALL_PROXY` environment variable

### Changed
- `f` always starts Flow, also from album, artist, playlist, genre and queue views
- Likes: `l` for the focused track, album or artist (search, artist and category pages), `L` for the playing track, `Ctrl+L` for the album or artist whose page is open; ♥ marks favorite albums and artists

### Fixed
- Config file holding your login is now readable only by you
- No more debug files with your account data left in `/tmp`
- Adding or removing an album from favorites no longer fails with an API error
- Logging out or changing profile stops offline downloads in progress, without leaving their files on disk
- Albums and playlists saved offline no longer list tracks whose download failed
- Downloaded music no longer disappears from Downloads after a crash
- No update prompt when deezer-tui was installed by a package manager, which handles updates itself
- Self-update no longer downloads through a shared file in `/tmp`

## [1.21.1] - 2026-11-14

### Fixed
- Favorites list no longer stuck on "Loading..." after liking or unliking a track
- Recently Played now shows ♥ on tracks that are in your favorites

## [1.21.0] - 2026-10-22

### Changed
- Tracks start playing almost immediately, even in FLAC
- Tracks follow each other with no gap
- Next track (`n`) starts instantly, a couple of seconds after a track begins
- Lower memory use while playing
- Playback picks up again by itself after a short network drop

### Fixed
- Seeking (`Ctrl+←` / `Ctrl+→`) works in FLAC
- Seeking forward on a track still loading no longer freezes the player
- Skipping no longer hangs when the network stalls
- Progress bar no longer runs ahead of the audio on a slow network
- Mouse moves no longer print `^[[<35;…M` garbage in the terminal

## [1.20.2] - 2026-10-22

### Fixed
- Albums with more than 25 tracks now list and play all tracks (#33)
- App no longer starts in offline mode on networks blocking 1.1.1.1: connectivity check now probes `www.deezer.com`, and a successful login clears offline mode (#34)

## [1.20.1] - 2026-10-08

### Fixed
- Recently played tracks no longer shown as favorites (♥)
- Shuffle favorites (`g`) no longer plays Recently Played when that list is open

## [1.20.0] - 2026-10-06

### Added
- Info modal: 
    * direct link to the changelog
    * What's new section with changelog on the first launch of a new version
- Check v1.19.0 interesting changes (released same day)

### Fixed
- Settings `config.json` changes in the TUI no longer revert after a volume change

## [1.19.0] - 2026-10-06

### Added
- Search: new "All" category (default) mixing every result type. `Enter` opens the matching view, or starts a mix on a track.
- 10-band graphic equalizer (`e`, or Settings → Equalizer): presets (Bass Boost, Rock, Vocal…), a global gain, applied live to the playing track
- Playlist sorting (`o`): Default / Recently added / Title / Artist / Album / Duration. Plays in the displayed order. Suggested in #30
- Playlist scrollbar
- List navigation keyboard shortcuts: `Home` / `End` jump to the first / last item, `PageUp` / `PageDown` move one screenful

## [1.18.0] - 2026-09-14

### Added
- Like/favorite track mechanism similar to Deezer web interface:
    * Player bar heart icon (`♥` / `♡`) for currently playing track with click-to-toggle
    * `L` (Shift+L) and `Ctrl+L` global shortcuts to toggle like on focused track or currently playing track
    * `L` / `f` shortcuts in Album, Playlist, Artist Top Tracks, and Genre track detail overlays
    * Heart indicator ` ♥` next to track titles across all lists and tables for liked tracks
    * Synchronized and cached favorite track IDs between daemon and client
    * Heart indicator (`♥`) in the terminal window/tab title when the playing track is liked

### Changed
- Vim Keys Collision: Made h, j, k, l navigation keys optional, toggleable from the Settings overlay, and disabled by default. When disabled, l works as the like shortcut along with L (Shift+L) and Ctrl+L. When enabled, l navigates right while L and Ctrl+L still toggle like without collisions.
- Current playing track marker in track lists is now animated. Paused tracks marker is `⏸`.

### Fixed
- Playing a track that Deezer substitutes with a `FALLBACK` release no longer breaks UI matching: the played track keeps the requested `SNG_ID` and credits, so its row shows the playing marker, the player bar heart reflects the real favorite state and the terminal title heart appears

## [1.17.0] - 2026-08-28

### Added
- Terminal integration (PR #26):
    * Panic hook restoring raw mode / alternate screen / cursor on crash
    * Dynamic terminal window title with the playing track (rewritten only when it changes)
    * `--status` with human-readable and `--json` output for tmux, Waybar, Polybar and scripts
    * CLI playback flags: `--play`, `--pause`, `--stop`, `--volume`, `--volume-up/down`, `--seek`, `--seek-forward/backward`, `--shuffle`, `--repeat`, `--like`, `--dislike`
    * Shell completions generator (`--completions bash|zsh|fish`), installed by `install.sh`

### Fixed
- `next`, `previous` and end-of-track auto-advance now play the downloaded copy of a track while offline, instead of refusing with "No internet connection" and falling silent (#27)
- While offline, a queue holding tracks that were never downloaded is walked forward to the next available one instead of stopping on the first miss (#27)
- A track fetch that fails on a connection lost mid-session falls back to the downloaded copy when there is one, instead of skipping the track (#27)
- Typing `i` in the filter of a downloaded playlist no longer opens the info modal instead of inserting the character; `?` had the same leak (#28)

### Security
- Track and artist names from the API are stripped of control characters before being written to the terminal title (OSC escape) or printed by `--status`; a `BEL` in a track name could previously close the OSC string and let the remainder be interpreted as terminal escape sequences

## [1.16.0] - 2026-08-17

### Added
- Title search inside an open playlist by title or artist (#22)

### Fixed
- Browser login on macOS no longer attempts the Linux-only `xdg-mime`/`.desktop` URI handler setup (which always failed silently); goes straight to the manual paste fallback
- `open_browser` now uses macOS's `open` instead of hoping `firefox`/`chromium` are literal binaries on `PATH`

## [1.15.2] - 2026-08-06

### Fixed
- Opening a private playlist is not working (#17)
- Previous track under shuffle now steps back through the tracks actually
  played, instead of jumping to the queue's preceding track

### Changed
- Shuffle is now a full pass over the queue — each track plays once per cycle —
  instead of an endless random walk.
- Enabling shuffle now turns repeat off. Shuffle + repeat can still be set by enabling shuffle first
- On "Repeat one" loops on current track + next/prev will resumes the shuffle
  cycle if shuffle is on

## [1.15.1] - 2026-08-06

### Fixed
- Client/daemon IPC desync causing "Communication error" JSON parse failures (#16, #19)
- Hardcoded French "titres" in the Albums and Playlists track-count column (#18)
- `r` (repeat) and `s` (shuffle) were ignored in every overlays (album, artist, playlist, podcast, genre, offline detail, waiting list) (#15)
- Private and collaborative playlists were missing from the Playlists tab (#17)
- The cursor now moves inside the viewport, which only scrolls once the cursor reaches an edge (#20)
- Expired pipe.deezer.com JWT is now refreshed and the call retried once, instead of surfacing "JWT token has expired, please reauthenticate" (#14)

## [1.15.0] - 2026-07-26

### Added
- Mouse support: 
    * click on menus, tabs, search bar...
    * scroll lists
    * can click `Flow` and `Shuffle play my favorite`
    * escape modales clicking background
    * right click to open track context menu
    * right click on bottom bar to open playing track's context menu
- Download a whole playlist for offline mode (from context menu `x`) with % progression (#13)
- New Playlists Offline tab 
- Offline filters for tracks, albums and playlists
- Offline context menu : can now remove a track, album or playlist from offline storage
- Search > Episodes, and Search > Podcasts is now working

### Changed
- Keyboard shortcut indicators now share same color and style everywhere in the app
- Background transparency is now a simple on/off toggle
- Improve album and artist page back button adding location indicators
- Modals no longer overlap the player bar
- Status notifications moved to the player bar's top and auto disappear after 7 seconds
- Removed the top header line (app title + status area)
- Offline albums and playlists tracks are now displayed in modals
- Track lists mark the playing track with a `●` bullet instead of `▶`, no longer confusable with the `>` cursor

### Fixed
- Opening a modal/overlay now dims the background
- The player bar now keeps its colors when an overlay is open
- Playlist and waiting-list modals now dim the background
- On image-capable terminals, closing a modal that overlapped the cover image no longer leaves fragments
- Favorites > Following page content

## [1.14.0] - 2026-07-19

### Added
- Fuzzy search (`/`) in the "Add to playlist" picker (#10)
- Repeat mode indicator (`[r]`) in the player bar

### Fixed
- Shuffle mode could get stuck unable to disable once MPRIS was active, due to a stale state reference kept after login (#11)
- Shuffle no longer replays the same track twice in a row, including right after the queue is extended
- Playlist contents were cached forever and never picked up tracks added from another device; playlists now refresh in the background on reopen (#12)
- Track count next to a playlist (Favorites > Playlists, and the "Add to playlist" picker) didn't update after tracks were added/removed from another device, even after the playlist's own track list had refreshed
- Deezer Flow could skip ahead in the stream instead of continuing sequentially when the loaded queue ran out
- Moods played only the first batch of tracks and then stopped instead of continuing
- Favorites > Recently Played header now shows the track count
- Playlist picker: `?` and `i` shortcuts no longer interrupt typing in the filter field

## [1.13.0] - 2026-06-27

### Added
- MPRIS support on Linux: hardware media keys (play/pause, next, previous) and desktop now-playing widgets (GNOME, KDE, `playerctl`, …) can control and observe playback (#9)

## [1.12.1] - 2026-05-20

### Fixed
- Favorites > Recently Played now shows actual play history in reverse-chronological order
- Tracks played in deezer-tui now show up in your Deezer listening history (Favorites > Recently Played and your profile on deezer.com), after ~30 s of playback

## [1.12.0] - 2026-05-19

### Changed
- Renamed `Radios` tab to `Explore`

### Added
- Explore > `Moods` (new)
- Explore > `Categories` (new), with detail page (Enter on a music category)
- Explore > `Radios` (previously Radios tab)
- Audio quality picker in settings (`Ctrl+O` > Audio quality): MP3 64 / 128 / 320 / FLAC

### Fixed
- Favorites > Recently Played failing to load when list contains user-uploaded MP3 tracks (#7)
- `quality` field in `config.json` now accepts the API names (`MP3_128`, `MP3_320`, `FLAC`, `MP3_64`), as shown in the player bar, and case-insensitive. Previously only the internal PascalCase form was accepted, causing the whole config to revert to defaults on parse failure (#8)

## [1.11.0] - 2026-05-06

### Added
- Context menu on a playlist (`x` shortcut), with "Rename" and "Delete" actions
- Create a new playlist from the "Add to playlist" modal

### Changed
- Playlist picker: only personal and collaborative playlists shown
- Context menu on a track inside a playlist detail shows "Remove from playlist" instead of "Add to playlist"

### Fixed
- Playlist picker GATEWAY_ERROR when adding a track to a playlist
- Adding a track already present in a playlist now shows a friendly notification instead of the raw API error

## [1.10.0] - 2026-04-15

### Added
- Similar artists section on the artist detail page
- Theme background transparency (#4)

### Changed
- "<< Back" navigation hint on artist/album pages (replaces tab bar)
- Reduced RAM footprint
- Improved artist/album page headers
- Improved offline display
- Improved playlist `[w]` shortcut

### Fixed
- Command line `-n`/`-b`/`-p` no longer crash (#5)
- Artist/album pages behaviors when a modal is displayed on top
- Album/artist left column focus on large windows
- Volume persisted across restarts
- Help modal scroll

## [1.9.0] - 2026-04-11

### Added
- Fuzzy filter for favorites and radios (#3)
- Favorites cache : speed up navigation (#2)

## [1.8.1] - 2026-04-10

### Added
- album and artist page left column scroll

### Changed
- improve album and artsit miniatures responsiveness

### Fixed
- deezer-tui core behavior on update
- API error : remove an artist from favorites

## [1.8.0] - 2026-03-31

### Added
- Deezer Flow support with `[f]` shortcut
- Add waiting list "Enter" event
- Track Forward `ctrl + 🠆` and backward `ctrl + 🠄`
- Project changelog

### Changed
- Volume display moved next to progress bar for cleaner layout

## [1.7.0] - 2026-03-31

### Added
- Auto-update mechanism for deezer-tui binary

## [1.6.0] - 2026-03-30

### Added
- Navigation history to recover overlay state after reconnecting
- Album/artist context menu
- Better keyboard shortcuts

### Fixed
- Time label background rendering over progress bar
- Quit shortcut now works from any page
- Halfblock miniatures noise artifacts

## [1.5.2] - 2026-03-22

### Fixed
- CircleCI release pipeline

## [1.5.1] - 2026-03-22

### Fixed
- Rust version compatibility

## [1.5.0] - 2026-03-22

### Added
- Artist detail page
- Album and artist miniatures (cover art)
- Command line options (`-q`/`--quit`)

### Fixed
- Quit shortcut behavior

## [1.4.0] - 2026-03-22

### Added
- Offline track mode (download and play without internet)
- Notifications moved to top status bar

### Fixed
- Offline track playing and UI navigation

## [1.3.0] - 2026-03-21

### Added
- Release script and version display in app info

## [1.2.0] - 2026-03-21

### Added
- Radio tab with Deezer radio stations
- Internationalization (i18n) with multiple language support
- Install script (`install.sh`)

### Fixed
- Some tracks not playing or loading slowly
- Next/previous track behavior when paused
- Status bar translations

## [1.1.1] - 2026-03-19

### Fixed
- Code formatting (`cargo fmt --check` compliance)

## [1.1.0] - 2026-03-19

### Added
- Waiting list (queue) overlay
- Playlist picker modal
- Album detail page with track listing
- Multi-category search (tracks, artists, albums, playlists, podcasts, episodes, profiles)

### Fixed
- Favorite sub-menu behavior
- Sudden UI exit crash

## [1.0.2] - 2026-03-12

### Changed
- Removed Windows from release targets (Unix-only: Linux, macOS)

## [1.0.1] - 2026-03-12

### Fixed
- CircleCI default Rust/Cargo version
- Code formatting checks

## [1.0.0] - 2026-03-06

### Added
- Initial release
- Deezer private API integration (ARL token + web browser login)
- Full audio streaming pipeline (Blowfish CBC decryption, symphonia decoding, rodio playback)
- Daemon/client architecture over Unix domain sockets
- Search with multi-category results
- Favorites management
- Track context menu (play next, add to queue, add to playlist, dislike, share)
- Settings menu with Deezer dark themes (Crimson, Emerald, Amber, Magenta, Halloween, etc.)
- Keyboard shortcuts help modal
- CircleCI build pipeline (Linux x86_64, Linux aarch64, macOS universal)
