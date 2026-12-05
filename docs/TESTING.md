# Testing deezer-tui

## Unit tests

```bash
cargo test
```

No network and no Deezer account needed.

## Running a development build

The first `deezer-tui` started becomes the background daemon, and later
launches connect to it. Stop the installed daemon before running your build,
otherwise your client talks to the old daemon:

```bash
deezer-tui -q
./target/release/deezer-tui      # or ./target/debug/deezer-tui
```

Logs are written only when `RUST_LOG` is set as the daemon starts:
`/tmp/deezer-daemon.log` and `/tmp/deezer-tui.log`.

```bash
RUST_LOG=debug ./target/debug/deezer-tui
```

### Another account, without touching yours

The configuration, the daemon socket, downloads and the cache all follow the
XDG directories. Point them at a private temporary directory to run a second
account next to yours:

```bash
deezer-tui -q
D=$(mktemp -d)
env XDG_CONFIG_HOME=$D/config XDG_DATA_HOME=$D/data XDG_CACHE_HOME=$D/cache ./target/release/deezer-tui
# when done
env XDG_CONFIG_HOME=$D/config ./target/release/deezer-tui -q
rm -rf "$D"
```

`$D/config/deezer-tui/config.json` holds that account's ARL in clear: delete
the directory afterwards.

## Simulating a Deezer Family administrator

Only a Family administrator's ARL can switch profiles. Debug builds read
`DEEZER_TUI_FAKE_FAMILY=N`: any account then acts as an administrator with `N`
profiles, its own plus `N-1` fake ones. Choosing a fake profile fails like a
refused profile switch, without contacting Deezer. Release builds ignore the
variable.

```bash
deezer-tui -q   # the daemon reads the variable when it starts
cargo build && DEEZER_TUI_FAKE_FAMILY=2 ./target/debug/deezer-tui
```

| What to check | How |
|---|---|
| Picker on first login | `N=2`: the picker opens after login. `Esc` logs out, erasing the stored ARL. |
| Profile loaded toast | Choose your own profile. |
| Settings → Change profile | `ctrl+o` → Change profile: the cursor starts on the current profile, `Esc` goes back to it. |
| Refused profile | Choose a fake profile: the error shows under the list. |
| Remembered profile failing | Daemon stopped, set `"family_profile_id": 1` in `config.json`, start with `N=2`: login error, `p` reopens the picker. |
| Administrator with no other profile | `N=1`: no picker, and Settings has no Change profile. |

Choosing your own profile stores it as `family_profile_id` in `config.json`:
set it back to `null` once done.

## Live tests

Tests marked `#[ignore]` reach deezer.com. Run them by name with `--ignored`.

| Test | Needs | Checks |
|---|---|---|
| `channel_pages_still_list_new_releases` | network | Discovery and genre new releases are still found in Deezer's pages. Run before each release. |
| `test_master_key` | network | The decryption key is still found in Deezer's web player. |
| `test_arl_login`, `test_search`, `test_favorites`, `test_get_track_with_token`, `podcast_episodes_are_playable` | `DEEZER_TEST_ARL` | Login, search, favorites and stream URLs with a real account. |
| `family_profile_authenticates_both_apis_and_jwt_refresh` | `DEEZER_TEST_ARL` of a Family administrator, `DEEZER_TEST_PROFILE_ID` | A profile login holds on both the gateway and GraphQL APIs. |

```bash
cargo test -p deezer-core channel_pages_still_list_new_releases -- --ignored --nocapture
```

An ARL gives full access to its account. Type it without leaving it in your
shell history, and never commit or paste it:

```bash
read -rs DEEZER_TEST_ARL && export DEEZER_TEST_ARL
cargo test -p deezer-core test_search -- --ignored
```

`DEEZER_TEST_PROFILE_ID` is the profile's user id: with `RUST_LOG=info`, the
daemon log prints it (`user_id`) on the `Authenticated successfully` line after
you choose the profile.
