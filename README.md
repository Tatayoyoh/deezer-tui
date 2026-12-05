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

## Features

✅ Login through deezer.com<br>
✅ A lot of [shortcuts](#useful-shortcuts)<br>
✅ Mouse events<br>
✅ Background player<br>
✅ Themes, from official Deezer themes<br>
✅ Audio quality selection (MP3 64/128/320, FLAC)<br>
✅ Translations <br>
✅ Offline mode with downloaded tracks<br>
✅ Album/Artist miniature (require Kitty or Ghostty for real image display)<br>
✅ Auto update<br>
✅ MPRIS support for Linux desktop environments : play/next track/previous track<br>
✅ CLI controls & status line integration (`--status`, `--json`, `--volume`, etc.) for tmux, Waybar, Polybar, and scripts<br>
✅ Shell completions generator for Bash, Zsh, and Fish (`--completions <shell>`)<br>
✅ Dynamic terminal window/tab title<br>
✅ 10-band biquad Equalizer

## Useful shortcuts

* Show shortcut list [`?`]
* settings [`ctrl+o`] or `escape` on main window
* background mode [`ctrl+z`]
* Deezer Flow [`f`]
* Mix inspired by the focused track, or the playing one [`m`]
* Element context menu : focused element [`x`], playing track [`ctrl+space`]
* Equalizer [`e`]
* Focused track's album page [`a`]
* Focused track's artist page [`t`]
* Waiting list [`w`]
* Seek forward on playing track [`ctrl+→`]
* Seek backward on playing track [`ctrl+←`]

## Deezer Family profiles

Log in with the Family administrator's ARL or use browser login. When multiple
profiles are available, choose one with ↑/↓ and press Enter, or click it. The
choice is remembered for the next launch; favorites, playback, and Flow use
that profile.
Members with their own login credentials must log in separately.

To change profiles, open Settings (`ctrl+o`) → Change profile, under Family
account; `Esc` keeps the current profile. If a remembered profile is no longer
available, press `p` on the login error screen to choose another profile with
the same ARL.

For live API validation, provide `DEEZER_TEST_ARL` and `DEEZER_TEST_PROFILE_ID`
through the environment, then run:

```bash
cargo test -p deezer-core family_profile_authenticates_both_apis_and_jwt_refresh -- --ignored
```

## In action

Simple search
![search](assets/search.gif)

Theme selection
![themes](assets/themes.gif)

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

### Test Deezer Family profiles without an administrator account

Debug builds read `DEEZER_TUI_FAKE_FAMILY=N`: any account then acts as a Family
administrator with `N` profiles, your own plus `N-1` fake ones. Choosing a fake
profile fails like a refused profile switch, without contacting Deezer. Release
builds ignore the variable.

```bash
deezer-tui -q   # the daemon reads the variable when it starts
cargo build && DEEZER_TUI_FAKE_FAMILY=2 ./target/debug/deezer-tui
```

`DEEZER_TUI_FAKE_FAMILY=1` gives an administrator with no other profile, so
Settings has no Change profile.
Choosing your own profile stores it as `family_profile_id` in `config.json`:
set it back to `null` once done.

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


