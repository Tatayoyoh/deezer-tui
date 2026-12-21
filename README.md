# Deezer TUI

[![CircleCI](https://dl.circleci.com/status-badge/img/gh/Tatayoyoh/deezer-tui/tree/main.svg?style=shield)](https://dl.circleci.com/status-badge/redirect/gh/Tatayoyoh/deezer-tui/tree/main)
[![Rust](https://img.shields.io/badge/Rust-1.75%2B-orange.svg?logo=rust)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Linux%20%7C%20macOS%20%7C%20WSL2-blue.svg)]()
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)
[![Claude](https://img.shields.io/badge/Claude-D97757?logo=claude&logoColor=fff)](#)

<div align="center">
    <img src="assets/logo.png" alt="Deezer TUI logo"/>
    <br>
    <h3>Bored to use 300M of RAM to play music ?</h3>
    <div align="center">
        For developers ❤️<br>
        Easy account login<br>
        Low memory footprint<br>
        Play music in the background<br>
        Compliant with Deezer features<br>
    </div>
</div>


## Install

Linux / macOS (one-liner)
```bash
curl -LsSf https://raw.githubusercontent.com/Tatayoyoh/deezer-tui/main/install.sh | sh
```

Or copy binary yourself
```bash
wget -qO deezer-tui "https://github.com/Tatayoyoh/deezer-tui/releases/latest/download/deezer-tui-linux-x86_64"
chmod +x deezer-tui
sudo mv deezer-tui /usr/local/bin/deezer-tui
```

## Modern interface

Deezer TUI ships with a responsive **Modern** layout tailored to both small and wide terminal windows:

* **Collapsible vertical sidebar** with a live cover art thumbnail:
  * On wide screens, navigate sections live from the sidebar (`Tab` to focus, `Ctrl+B` to pin or collapse).
  * On narrow screens, `Tab` opens a full-height overlay drawer with single-letter jump shortcuts.
* **Command palette** (`Ctrl+P`): fuzzy-search across sections, playlists, and quick actions from anywhere.
* **Docked waiting list** (`w`): opens side-by-side on wide screens, or as a popup on compact terminals.

Prefer the original horizontal tabs? Switch back to the **Classic** layout anytime in Settings (`Ctrl+O`) → Layout.

## Features

✅ Responsive Modern layout with collapsible sidebar, docked waiting list, and Command Palette (`Ctrl+P`) — Classic tab layout also available<br>
✅ Login through deezer.com<br>
✅ Deezer Family profiles<br>
✅ A lot of [shortcuts](#useful-shortcuts)<br>
✅ Mouse events<br>
✅ Background player (preserves your navigation state when reopening)<br>
✅ Themes, from official Deezer themes<br>
✅ Audio quality selection (MP3 64/128/320, FLAC)<br>
✅ Translations<br>
✅ Offline mode with downloaded tracks<br>
✅ Album/Artist miniature in the sidebar and detail views (requires Kitty or Ghostty for real image display)<br>
✅ Auto update<br>
✅ MPRIS support for Linux desktop environments: play/next track/previous track<br>
✅ CLI controls & status line integration (`--status`, `--json`, `--volume`, etc.) for tmux, Waybar, Polybar, and scripts<br>
✅ Shell completions generator for Bash, Zsh, and Fish (`--completions <shell>`)<br>
✅ Dynamic terminal window/tab title<br>
✅ 10-band biquad Equalizer<br>
✅ HTTP and SOCKS5 proxies (`HTTPS_PROXY`, `ALL_PROXY`)<br>

## Useful shortcuts

* Show shortcut list [`?`]
* Command palette — jump to sections, playlists, or actions [`Ctrl+P`]
* Focus sidebar (or open navigation drawer on narrow screens) [`Tab`]
* Pin / collapse sidebar on wide screens [`Ctrl+B`]
* Docked / popup waiting list [`w`]
* Clear search or filter input [`Alt+Backspace`]
* Settings [`Ctrl+O`] or `Esc` on main window
* Background mode [`Ctrl+Z`] / [`Ctrl+C`]
* Quit and stop playback [`Ctrl+Q`] (or `deezer-tui -q`)
* Deezer Flow [`f`]
* Mix inspired by the focused track, or the playing one [`m`]
* Like the focused element [`l`]
* Like the playing track [`L`]
* Like an album/artist on its own page [`Ctrl+L`]
* Element context menu for focused element [`x`]
* Element context menu for playing track [`Ctrl+Space`]
* Equalizer [`e`]
* Focused track's album page [`a`]
* Focused track's artist page [`t`]
* Seek forward on playing track [`Ctrl+→`]
* Seek backward on playing track [`Ctrl+←`]

## In action

### Navigation, sidebar & command palette (`Ctrl+P`, `Tab`, `Ctrl+B`)
![navigation](assets/navigation.gif)

### Search & docked waiting list (`/`, `w`)
![search](assets/search.gif)

### Compact terminal drawer (`Tab` + single-letter shortcuts)
![compact](assets/compact.gif)

### Theme selection (all 11 official Deezer themes)
![themes](assets/themes.gif)

## Custom actions

You can bind numeric keys **`1`–`9`** to external commands in `~/.config/deezer-tui/config.json`:

```json
{
  "custom_actions": {
    "1": ["wl-copy", "{url}"],
    "2": ["xdg-open", "{url}"]
  }
}
```

- **Recommended format (array)**: `["program", "arg1", "{url}"]` executes the program directly without invoking a shell.
- **Shell string format**: `"wl-copy {url}"` is also supported; placeholders are expanded via `DEEZER_*` environment variables (`DEEZER_URL`, `DEEZER_ID`, `DEEZER_TYPE`, `DEEZER_TITLE`, `DEEZER_ARTIST`) so track metadata is never parsed as shell syntax.
- **Placeholders**: `{url}`, `{id}`, `{type}` (`track`, `album`, `artist`, `playlist`, `podcast`, `episode`), `{title}`, and `{artist}`.
- **Target**: acts on the currently focused item (or the album/artist/playlist when its info panel is focused, falling back to the currently playing track). Configured actions also appear in the help screen (`?`).
- **Security**: only digits `"1"`–`"9"` are accepted (built-in shortcuts cannot be overridden), and on Unix `config.json` must not be writable by group or others (`chmod 600`).

## Build on your system

First install
```bash
sudo apt install pkg-config
sudo apt install libasound2-dev
curl https://sh.rustup.rs -sSf | sh
source ~/.bashrc
```

Build
```bash
cargo build --release
```

Tests, development builds and live checks: [docs/TESTING.md](docs/TESTING.md).

Packaging for a distribution: [docs/PACKAGING.md](docs/PACKAGING.md).

## Made with our brave Claude Code

And drived by human goods ideas.

To be honest, I am not a Rust developer :p. Rust was a good match for this project 👍.

[Caveman](https://github.com/juliusbrussee/caveman) is used to compress CLAUDE.md prompt, saving some session tokens.

## Other goods projects

Deezer players
* https://github.com/aunetx/deezer-linux - Deezer desktop app packaged into a webview
* https://github.com/yne/dzr - Deezer music from command line
* https://github.com/Minuga-RC/deezer-tui - another good TUI for Deezer 
* https://gitlab.com/ColinDuquesnoy/MellowPlayer - Deezer desktop app packaged into a webview

Terminal audio players
* https://github.com/tramhao/termusic
* https://musikcube.com/
* https://github.com/timdubbins/tap
* https://github.com/ravachol/kew
* https://www.kariliq.nl/siren/
* https://github.com/raziman18/gomu
* https://github.com/dhulihan/grump
* https://github.com/Kingtous/RustPlayer


