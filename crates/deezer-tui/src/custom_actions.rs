use std::process::Stdio;

use tokio::process::Command;
use tokio::sync::mpsc;

/// Metadata for the currently selected or playing item passed to a custom action.
#[derive(Debug, Clone)]
pub struct ActionTarget {
    pub kind: &'static str,
    pub id: String,
    pub url: String,
    pub title: String,
    pub artist: String,
}

/// Completion notification for a background custom action.
pub struct CustomActionEvent {
    pub ok: bool,
    pub message: String,
}

/// Safely quote a value for POSIX shells using single quotes.
pub fn shell_quote(s: &str) -> String {
    if cfg!(windows) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Expand `{url}`, `{id}`, `{type}`, `{title}`, and `{artist}` placeholders
/// with shell-escaped values.
pub fn render_command(template: &str, target: &ActionTarget) -> String {
    template
        .replace("{url}", &shell_quote(&target.url))
        .replace("{id}", &shell_quote(&target.id))
        .replace("{type}", &shell_quote(target.kind))
        .replace("{title}", &shell_quote(&target.title))
        .replace("{artist}", &shell_quote(&target.artist))
}

/// Run a configured custom command in the background and report completion.
pub fn spawn_action(
    key: String,
    template: String,
    target: ActionTarget,
    tx: mpsc::UnboundedSender<CustomActionEvent>,
) {
    let rendered = render_command(&template, &target);
    let label = if target.artist.is_empty() {
        target.title.clone()
    } else {
        format!("{} - {}", target.artist, target.title)
    };

    tokio::spawn(async move {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(&rendered);
            c
        } else {
            let mut c = Command::new("sh");
            c.arg("-c").arg(&rendered);
            c
        };

        cmd.stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        match cmd.output().await {
            Ok(out) if out.status.success() => {
                let _ = tx.send(CustomActionEvent {
                    ok: true,
                    message: format!("Action [{key}] done: {label}"),
                });
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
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

    #[test]
    fn renders_and_escapes_placeholders() {
        let target = ActionTarget {
            kind: "track",
            id: "12345".to_string(),
            url: "https://www.deezer.com/track/12345".to_string(),
            title: "Don't Stop".to_string(),
            artist: "AC/DC".to_string(),
        };
        let cmd = render_command(
            "echo {type} {id} {url} {artist} {title}",
            &target,
        );
        assert!(cmd.contains("'track'"));
        assert!(cmd.contains("'12345'"));
        assert!(cmd.contains("'https://www.deezer.com/track/12345'"));
        assert!(cmd.contains("'AC/DC'"));
        assert!(cmd.contains("'Don'\\''t Stop'"));
    }
}
