# Packaging deezer-tui

## Build

```bash
cargo build --release --locked --no-default-features
# binary: target/release/deezer-tui
```

`--no-default-features` leaves out the self-update: the binary never asks
GitHub for a new release, never shows the update prompt and never runs `sudo`.
Your package manager stays in charge of updates. The "what's new" notes shown
on the first start of a new version still work.

The default build (`cargo build --release`, used for the GitHub releases and
`install.sh`) keeps the self-update, but even then it is never offered when the
binary sits under a package manager's prefix: `/usr/bin`, `/usr/sbin`,
`/usr/lib`, `/usr/libexec`, `/bin`, `/sbin`, `/opt/homebrew`,
`/usr/local/Cellar`, `/home/linuxbrew/.linuxbrew`, `/nix/store`, `/snap`.

Minimum Rust version: 1.90.

## Dependencies

| | Build | Run |
|---|---|---|
| Linux | `pkg-config`, ALSA and OpenSSL development headers | ALSA (`libasound`), OpenSSL (`libssl`) |
| macOS | none | none |

Desktop media keys use MPRIS over D-Bus on Linux, through a pure-Rust D-Bus
client: no `libdbus` needed.

## Shell completions

```bash
deezer-tui --completions bash > deezer-tui.bash
deezer-tui --completions zsh  > _deezer-tui
deezer-tui --completions fish > deezer-tui.fish
```

Install them in your distribution's usual completion directories.
