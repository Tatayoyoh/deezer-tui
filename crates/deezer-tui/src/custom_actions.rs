use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use deezer_core::api::models::{DisplayItem, ItemKind, TrackData};
use deezer_core::config::{Config, CustomActionCommand};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::mpsc;
use tracing::warn;

/// Maximum bytes read from a failing custom action's stderr for the error toast.
const MAX_STDERR_BYTES: usize = 4096;
/// Maximum time spent draining stderr after a failing child process has exited.
const STDERR_READ_TIMEOUT: Duration = Duration::from_millis(250);

/// Metadata for the currently focused or playing item passed to a custom action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionTarget {
    pub kind: &'static str,
    pub id: String,
    pub url: String,
    pub title: String,
    pub artist: String,
}

impl ActionTarget {
    pub fn track(track: &TrackData) -> Self {
        Self {
            kind: "track",
            id: track.track_id.clone(),
            url: format!("https://www.deezer.com/track/{}", track.track_id),
            title: track.title.clone(),
            artist: track.artist.clone(),
        }
    }

    pub fn episode(track: &TrackData) -> Self {
        Self {
            kind: "episode",
            id: track.track_id.clone(),
            url: format!("https://www.deezer.com/episode/{}", track.track_id),
            title: track.title.clone(),
            artist: track.artist.clone(),
        }
    }

    pub fn album(album_id: impl Into<String>, title: impl Into<String>, artist: impl Into<String>) -> Self {
        let id = album_id.into();
        Self {
            kind: "album",
            url: format!("https://www.deezer.com/album/{id}"),
            id,
            title: title.into(),
            artist: artist.into(),
        }
    }

    pub fn playlist(playlist_id: impl Into<String>, title: impl Into<String>) -> Self {
        let id = playlist_id.into();
        Self {
            kind: "playlist",
            url: format!("https://www.deezer.com/playlist/{id}"),
            id,
            title: title.into(),
            artist: String::new(),
        }
    }

    pub fn artist(artist_id: impl Into<String>, name: impl Into<String>) -> Self {
        let id = artist_id.into();
        Self {
            kind: "artist",
            url: format!("https://www.deezer.com/artist/{id}"),
            id,
            title: name.into(),
            artist: String::new(),
        }
    }

    pub fn podcast(show_id: impl Into<String>, title: impl Into<String>) -> Self {
        let id = show_id.into();
        Self {
            kind: "podcast",
            url: format!("https://www.deezer.com/show/{id}"),
            id,
            title: title.into(),
            artist: String::new(),
        }
    }

    /// Build an `ActionTarget` from a `DisplayItem`, respecting `ItemKind` and
    /// `SearchCategory::All` layout (where album artist lives in `col3`).
    pub fn from_display_item(item: &DisplayItem) -> Option<Self> {
        match item.kind() {
            ItemKind::Track => item.track.as_ref().map(Self::track),
            ItemKind::Episode => item.track.as_ref().map(Self::episode),
            ItemKind::Album => item.album_id.as_ref().map(|id| {
                let artist = if item.col2.is_empty() {
                    item.col3.clone()
                } else {
                    item.col2.clone()
                };
                Self::album(id.clone(), item.col1.clone(), artist)
            }),
            ItemKind::Playlist => item
                .playlist_id
                .as_ref()
                .map(|id| Self::playlist(id.clone(), item.col1.clone())),
            ItemKind::Artist => item
                .artist_id
                .as_ref()
                .map(|id| Self::artist(id.clone(), item.col1.clone())),
            ItemKind::Podcast => item
                .show_id
                .as_ref()
                .map(|id| Self::podcast(id.clone(), item.col1.clone())),
            ItemKind::Profile => None,
        }
    }
}

/// Completion notification for a background custom action.
pub struct CustomActionEvent {
    pub ok: bool,
    pub message: String,
}

/// Only digits `"1"` through `"9"` are allowed as custom action keys so
/// built-in shortcuts (`Space`, `a`, `o`, `w`, vim keys, etc.) can never be
/// shadowed or hijacked.
pub fn is_valid_action_key(key: &str) -> bool {
    matches!(key, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
}

/// Filter a loaded `custom_actions` map to valid `"1"`..=`"9"` keys, logging
/// a warning for any ignored entries.
pub fn filter_valid_actions(
    actions: BTreeMap<String, CustomActionCommand>,
) -> BTreeMap<String, CustomActionCommand> {
    let mut valid = BTreeMap::new();
    for (key, cmd) in actions {
        if is_valid_action_key(&key) {
            valid.insert(key, cmd);
        } else {
            warn!(
                key = %key,
                "Ignoring custom_actions entry: only keys \"1\"..\"9\" are allowed"
            );
        }
    }
    valid
}

/// Verify that `config.json` is not writable by other local users before
/// executing external commands defined in it.
#[cfg(unix)]
pub fn check_config_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let euid = unsafe { libc::geteuid() };

    if let Some(parent) = path.parent() {
        let dir_meta = std::fs::metadata(parent)
            .map_err(|e| format!("cannot inspect config dir: {e}"))?;
        if dir_meta.uid() != euid && dir_meta.uid() != 0 {
            return Err("config directory is owned by another user".into());
        }
        if dir_meta.mode() & 0o002 != 0 {
            return Err("config directory is world-writable (run chmod 700)".into());
        }
    }

    let file_meta =
        std::fs::metadata(path).map_err(|e| format!("cannot inspect config.json: {e}"))?;
    if file_meta.uid() != euid && file_meta.uid() != 0 {
        return Err("config.json is owned by another user".into());
    }
    if file_meta.mode() & 0o022 != 0 {
        return Err("config.json is writable by group/others (run chmod 600)".into());
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn check_config_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

fn match_placeholder(rest: &str) -> Option<(&'static str, usize)> {
    const PLACEHOLDERS: [(&str, &str); 5] = [
        ("{url}", "DEEZER_URL"),
        ("{id}", "DEEZER_ID"),
        ("{type}", "DEEZER_TYPE"),
        ("{title}", "DEEZER_TITLE"),
        ("{artist}", "DEEZER_ARTIST"),
    ];
    for (token, env_name) in PLACEHOLDERS {
        if rest.starts_with(token) {
            return Some((env_name, token.len()));
        }
    }
    None
}

fn placeholder_value<'a>(env_name: &str, target: &'a ActionTarget) -> &'a str {
    match env_name {
        "DEEZER_URL" => &target.url,
        "DEEZER_ID" => &target.id,
        "DEEZER_TYPE" => target.kind,
        "DEEZER_TITLE" => &target.title,
        "DEEZER_ARTIST" => &target.artist,
        _ => "",
    }
}

/// Expand `{url}`, `{id}`, `{type}`, `{title}`, and `{artist}` in a **single
/// pass** (never re-scanning substituted values) for direct `argv` execution.
pub fn expand_arg(template: &str, target: &ActionTarget) -> String {
    let mut out = String::with_capacity(template.len());
    let mut i = 0;
    while i < template.len() {
        let rest = &template[i..];
        if let Some((env_name, len)) = match_placeholder(rest) {
            out.push_str(placeholder_value(env_name, target));
            i += len;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Rewrite a POSIX shell template in a single pass so placeholders reference
/// `DEEZER_*` environment variables instead of interpolating untrusted metadata
/// into shell syntax.
pub fn render_shell_command_unix(template: &str) -> String {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Single,
        Double,
    }

    let mut out = String::with_capacity(template.len() + 32);
    let mut quote = Quote::None;
    let mut escaped = false;
    let mut i = 0;

    while i < template.len() {
        let rest = &template[i..];
        if !escaped {
            if let Some((env_name, len)) = match_placeholder(rest) {
                match quote {
                    Quote::None => {
                        out.push_str("\"$");
                        out.push_str(env_name);
                        out.push('"');
                    }
                    Quote::Double => {
                        out.push('$');
                        out.push_str(env_name);
                    }
                    Quote::Single => {
                        out.push_str("'\"$");
                        out.push_str(env_name);
                        out.push_str("\"'");
                    }
                }
                i += len;
                continue;
            }
        }

        let ch = rest.chars().next().unwrap();
        if escaped {
            escaped = false;
        } else {
            match (quote, ch) {
                (Quote::None, '\\') | (Quote::Double, '\\') => escaped = true,
                (Quote::None, '\'') => quote = Quote::Single,
                (Quote::Single, '\'') => quote = Quote::None,
                (Quote::None, '"') => quote = Quote::Double,
                (Quote::Double, '"') => quote = Quote::None,
                _ => {}
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Rewrite a Windows PowerShell template in a single pass so placeholders
/// reference `$env:DEEZER_*` instead of interpolating untrusted metadata.
pub fn render_shell_command_windows(template: &str) -> String {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Single,
        Double,
    }

    let mut out = String::with_capacity(template.len() + 32);
    let mut quote = Quote::None;
    let mut escaped = false;
    let mut i = 0;

    while i < template.len() {
        let rest = &template[i..];

        // If the user wrote a single-quoted standalone placeholder like `'{url}'`,
        // unwrap the quotes so PowerShell evaluates `$env:DEEZER_URL` safely.
        if !escaped && quote == Quote::None && rest.starts_with('\'') {
            let after_quote = &rest[1..];
            if let Some((env_name, len)) = match_placeholder(after_quote) {
                if after_quote[len..].starts_with('\'') {
                    out.push_str("$env:");
                    out.push_str(env_name);
                    i += 1 + len + 1;
                    continue;
                }
            }
        }

        if !escaped && quote != Quote::Single {
            if let Some((env_name, len)) = match_placeholder(rest) {
                out.push_str("$env:");
                out.push_str(env_name);
                i += len;
                continue;
            }
        }

        let ch = rest.chars().next().unwrap();
        if escaped {
            escaped = false;
        } else {
            match (quote, ch) {
                (Quote::None, '`') | (Quote::Double, '`') => escaped = true,
                (Quote::None, '\'') => quote = Quote::Single,
                (Quote::Single, '\'') => quote = Quote::None,
                (Quote::None, '"') => quote = Quote::Double,
                (Quote::Double, '"') => quote = Quote::None,
                _ => {}
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn build_command(action: &CustomActionCommand, target: &ActionTarget) -> Result<Command, String> {
    let mut cmd = match action {
        CustomActionCommand::Args(parts) => {
            let expanded: Vec<String> = parts.iter().map(|p| expand_arg(p, target)).collect();
            let Some((program, args)) = expanded.split_first() else {
                return Err("empty command list".into());
            };
            if program.trim().is_empty() {
                return Err("empty program name".into());
            }
            let mut c = Command::new(program);
            c.args(args);
            c
        }
        CustomActionCommand::Shell(template) => {
            if template.trim().is_empty() {
                return Err("empty command".into());
            }
            if cfg!(windows) {
                let rendered = render_shell_command_windows(template);
                let mut c = Command::new("powershell");
                c.args(["-NoProfile", "-NonInteractive", "-Command", &rendered]);
                c
            } else {
                let rendered = render_shell_command_unix(template);
                let mut c = Command::new("sh");
                c.arg("-c").arg(&rendered);
                c
            }
        }
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env("DEEZER_URL", &target.url)
        .env("DEEZER_ID", &target.id)
        .env("DEEZER_TYPE", target.kind)
        .env("DEEZER_TITLE", &target.title)
        .env("DEEZER_ARTIST", &target.artist);

    Ok(cmd)
}

/// Run a configured custom command in the background and report completion.
pub fn spawn_action(
    key: String,
    action: CustomActionCommand,
    target: ActionTarget,
    tx: mpsc::UnboundedSender<CustomActionEvent>,
) {
    if let Some(config_path) = Config::path() {
        if config_path.exists() {
            if let Err(reason) = check_config_permissions(&config_path) {
                let _ = tx.send(CustomActionEvent {
                    ok: false,
                    message: format!("Action [{key}] blocked: {reason}"),
                });
                return;
            }
        }
    }

    let label = if target.artist.is_empty() {
        target.title.clone()
    } else {
        format!("{} - {}", target.artist, target.title)
    };

    let mut cmd = match build_command(&action, &target) {
        Ok(c) => c,
        Err(reason) => {
            let _ = tx.send(CustomActionEvent {
                ok: false,
                message: format!("Action [{key}] error: {reason}"),
            });
            return;
        }
    };

    tokio::spawn(async move {
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(CustomActionEvent {
                    ok: false,
                    message: format!("Action [{key}] error: {e}"),
                });
                return;
            }
        };

        let stderr_pipe = child.stderr.take();

        // Wait on the direct child process only (not EOF on stderr), so tools
        // that fork a background helper (like `wl-copy` or `xdg-open`) report
        // completion promptly instead of hanging forever.
        match child.wait().await {
            Ok(status) if status.success() => {
                drop(stderr_pipe);
                let _ = tx.send(CustomActionEvent {
                    ok: true,
                    message: format!("Action [{key}] done: {label}"),
                });
            }
            Ok(_status) => {
                let mut buf = Vec::new();
                if let Some(stderr) = stderr_pipe {
                    let mut limited = stderr.take(MAX_STDERR_BYTES as u64);
                    let _ = tokio::time::timeout(
                        STDERR_READ_TIMEOUT,
                        limited.read_to_end(&mut buf),
                    )
                    .await;
                }
                let stderr = String::from_utf8_lossy(&buf);
                let first_line = stderr
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim())
                    .unwrap_or("command failed");
                let _ = tx.send(CustomActionEvent {
                    ok: false,
                    message: format!("Action [{key}] failed: {first_line}"),
                });
            }
            Err(e) => {
                let _ = tx.send(CustomActionEvent {
                    ok: false,
                    message: format!("Action [{key}] error: {e}"),
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_target() -> ActionTarget {
        ActionTarget {
            kind: "track",
            id: "12345".to_string(),
            url: "https://www.deezer.com/track/12345".to_string(),
            title: "Don't Stop".to_string(),
            artist: "AC/DC".to_string(),
        }
    }

    #[test]
    fn valid_keys_are_digits_1_to_9_only() {
        for digit in '1'..='9' {
            assert!(is_valid_action_key(&digit.to_string()));
        }
        for invalid in ["0", "a", "y", "o", "Y", " ", "10", "", "Ctrl+1"] {
            assert!(
                !is_valid_action_key(invalid),
                "expected {invalid:?} to be rejected"
            );
        }
    }

    #[test]
    fn expand_arg_is_single_pass_and_resists_second_order_injection() {
        let target = ActionTarget {
            kind: "track",
            id: "42".to_string(),
            url: "https://www.deezer.com/track/42".to_string(),
            title: "Track {artist} $(id)".to_string(),
            artist: "; rm -rf / #".to_string(),
        };
        let expanded = expand_arg("{title}", &target);
        assert_eq!(expanded, "Track {artist} $(id)");
        let combined = expand_arg("{artist} - {title} ({url})", &target);
        assert_eq!(
            combined,
            "; rm -rf / # - Track {artist} $(id) (https://www.deezer.com/track/42)"
        );
    }

    #[test]
    fn unix_shell_render_uses_env_vars_and_respects_quotes() {
        assert_eq!(
            render_shell_command_unix("wl-copy {url}"),
            "wl-copy \"$DEEZER_URL\""
        );
        assert_eq!(
            render_shell_command_unix("notify-send \"{artist} - {title}\""),
            "notify-send \"$DEEZER_ARTIST - $DEEZER_TITLE\""
        );
        assert_eq!(
            render_shell_command_unix("echo '{title}'"),
            "echo ''\"$DEEZER_TITLE\"''"
        );
        assert_eq!(
            render_shell_command_unix("echo {type} {id} {url} {artist} {title}"),
            "echo \"$DEEZER_TYPE\" \"$DEEZER_ID\" \"$DEEZER_URL\" \"$DEEZER_ARTIST\" \"$DEEZER_TITLE\""
        );
    }

    #[test]
    fn windows_shell_render_uses_powershell_env_vars() {
        assert_eq!(
            render_shell_command_windows("Start-Process {url}"),
            "Start-Process $env:DEEZER_URL"
        );
        assert_eq!(
            render_shell_command_windows("Write-Output \"{artist} - {title}\""),
            "Write-Output \"$env:DEEZER_ARTIST - $env:DEEZER_TITLE\""
        );
        assert_eq!(
            render_shell_command_windows("Write-Output '{url}'"),
            "Write-Output $env:DEEZER_URL"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_shell_execution_blocks_metadata_injection() {
        let marker = std::env::temp_dir().join(format!(
            "deezer-tui-injection-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&marker);

        let hostile = ActionTarget {
            kind: "track",
            id: "1".to_string(),
            url: "https://www.deezer.com/track/1".to_string(),
            title: format!("Foo {{artist}} $(touch {}) ' \" ; touch {} #", marker.display(), marker.display()),
            artist: format!("; touch {} #", marker.display()),
        };

        // Test unquoted, double-quoted, and single-quoted shell templates
        for template in [
            "printf '%s' {title}",
            "printf '%s' \"{title}\"",
            "printf '%s' '{title}'",
        ] {
            let rendered = render_shell_command_unix(template);
            let out = Command::new("sh")
                .arg("-c")
                .arg(&rendered)
                .env("DEEZER_URL", &hostile.url)
                .env("DEEZER_ID", &hostile.id)
                .env("DEEZER_TYPE", hostile.kind)
                .env("DEEZER_TITLE", &hostile.title)
                .env("DEEZER_ARTIST", &hostile.artist)
                .output()
                .await
                .unwrap();
            assert!(out.status.success(), "template {template} failed");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                hostile.title,
                "template {template} altered payload"
            );
            assert!(
                !marker.exists(),
                "command injection occurred for template {template}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_permission_check_rejects_group_or_world_writable_config() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "deezer-tui-perm-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        let file = dir.join("config.json");
        std::fs::write(&file, "{}").unwrap();

        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(check_config_permissions(&file).is_ok());

        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(check_config_permissions(&file).is_ok());

        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o664)).unwrap();
        assert!(check_config_permissions(&file).is_err());

        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o602)).unwrap();
        assert!(check_config_permissions(&file).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn display_item_mapping_handles_all_search_albums_and_episodes() {
        let mut album = DisplayItem {
            col1: "Discovery".into(),
            col2: String::new(),
            col3: "Daft Punk".into(),
            col4: String::new(),
            track: None,
            album_id: Some("302127".into()),
            playlist_id: None,
            artist_id: None,
            show_id: None,
            kind: Some(ItemKind::Album),
        };
        let target = ActionTarget::from_display_item(&album).unwrap();
        assert_eq!(target.kind, "album");
        assert_eq!(target.url, "https://www.deezer.com/album/302127");
        assert_eq!(target.title, "Discovery");
        assert_eq!(target.artist, "Daft Punk");

        // Regular album row puts artist in col2
        album.col2 = "Daft Punk".into();
        album.col3 = "14 tracks".into();
        let target = ActionTarget::from_display_item(&album).unwrap();
        assert_eq!(target.artist, "Daft Punk");

        // Episode uses /episode/{id}
        let episode = DisplayItem {
            col1: "Ep 1".into(),
            col2: "My Podcast".into(),
            col3: String::new(),
            col4: String::new(),
            track: Some(TrackData {
                track_id: "999".into(),
                title: "Ep 1".into(),
                artist: "My Podcast".into(),
                artist_id: None,
                album: String::new(),
                duration: "60".into(),
                album_picture: String::new(),
                album_id: None,
                track_token: None,
                md5_origin: String::new(),
                fallback: None,
                direct_stream_url: None,
                date_add: 0,
            }),
            album_id: None,
            playlist_id: None,
            artist_id: None,
            show_id: Some("55".into()),
            kind: Some(ItemKind::Episode),
        };
        let ep_target = ActionTarget::from_display_item(&episode).unwrap();
        assert_eq!(ep_target.kind, "episode");
        assert_eq!(ep_target.url, "https://www.deezer.com/episode/999");

        // Sanity check build_command rejects empty entries
        assert!(build_command(&CustomActionCommand::Args(vec![]), &sample_target()).is_err());
        assert!(build_command(&CustomActionCommand::Shell("   ".into()), &sample_target()).is_err());
    }
}
