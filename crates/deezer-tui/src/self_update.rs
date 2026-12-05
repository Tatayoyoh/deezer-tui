//! Self-update from GitHub releases.
//!
//! Distribution packages build without the `self-update` feature: the release
//! check and the installer are then left out of the binary (no request to
//! GitHub, no update prompt, no `sudo`). A binary a package manager installed
//! never offers updates either, whatever the build.

use std::path::{Path, PathBuf};

use anyhow::Result;

/// Whether to look for a newer release at startup.
pub fn enabled(skip_update_check: bool) -> bool {
    cfg!(feature = "self-update")
        && !skip_update_check
        && !std::env::current_exe().is_ok_and(|exe| installed_by_package_manager(&exe))
}

/// Package managers deliver updates themselves, and overwriting a file they
/// track breaks their checksums. `~/.local/bin` (install.sh) and
/// `/usr/local/bin` are not theirs. `current_exe` is the resolved path, so a
/// Homebrew symlink in `/usr/local/bin` shows up under its `Cellar`.
fn installed_by_package_manager(exe: &Path) -> bool {
    const PREFIXES: [&str; 11] = [
        "/usr/bin",
        "/usr/sbin",
        "/usr/lib",
        "/usr/libexec",
        "/bin",
        "/sbin",
        "/opt/homebrew",
        "/usr/local/Cellar",
        "/home/linuxbrew/.linuxbrew",
        "/nix/store",
        "/snap",
    ];
    PREFIXES.iter().any(|prefix| exe.starts_with(prefix))
}

/// Check GitHub for a newer release. Returns (version, download_url) if newer.
#[cfg(feature = "self-update")]
pub async fn check() -> Option<(String, String)> {
    let url = "https://api.github.com/repos/Tatayoyoh/deezer-tui/releases/latest";

    let client = reqwest::Client::builder()
        .user_agent("deezer-tui")
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .ok()?;

    let resp = client.get(url).send().await.ok()?;
    let json: serde_json::Value = resp.json().await.ok()?;

    let tag = json["tag_name"].as_str()?;
    let remote_version = tag.strip_prefix('v').unwrap_or(tag);
    let current_version = env!("CARGO_PKG_VERSION");

    if !version_is_newer(remote_version, current_version) {
        return None;
    }

    // Select correct asset for this platform
    let asset_name = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "deezer-tui-linux-x86_64",
        ("linux", "aarch64") => "deezer-tui-linux-aarch64",
        ("macos", _) => "deezer-tui-macos-universal",
        _ => return None,
    };

    let assets = json["assets"].as_array()?;
    let download_url = assets
        .iter()
        .find(|a| a["name"].as_str() == Some(asset_name))
        .and_then(|a| a["browser_download_url"].as_str())
        .map(String::from)?;

    Some((remote_version.to_string(), download_url))
}

#[cfg(not(feature = "self-update"))]
pub async fn check() -> Option<(String, String)> {
    None
}

/// Simple semver comparison: returns true if `remote` > `current`.
#[cfg(feature = "self-update")]
fn version_is_newer(remote: &str, current: &str) -> bool {
    let parse = |s: &str| -> (u32, u32, u32) {
        let parts: Vec<u32> = s.split('.').filter_map(|p| p.parse().ok()).collect();
        (
            parts.first().copied().unwrap_or(0),
            parts.get(1).copied().unwrap_or(0),
            parts.get(2).copied().unwrap_or(0),
        )
    };
    parse(remote) > parse(current)
}

/// Download the new binary and replace the current executable.
/// Returns the path of the installed binary.
///
/// The download goes next to the binary when its directory is writable (the
/// rename is then atomic), otherwise into a private directory `sudo install`
/// copies from. Never through a fixed path in a shared directory, where
/// another user could plant a file or symlink before `sudo` runs.
#[cfg(feature = "self-update")]
pub async fn install(download_url: &str) -> Result<PathBuf> {
    let current_exe = std::env::current_exe()
        .map_err(|e| anyhow::anyhow!("Cannot determine current binary path: {e}"))?;

    let client = reqwest::Client::builder()
        .user_agent("deezer-tui")
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let resp = client.get(download_url).send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("Download failed: HTTP {}", resp.status());
    }
    let bytes = resp.bytes().await?;

    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Invalid binary path"))?;
    if let Ok(staged) = write_new_file(exe_dir, &bytes) {
        if let Err(e) = std::fs::rename(&staged, &current_exe) {
            let _ = std::fs::remove_file(&staged);
            anyhow::bail!("Cannot replace {}: {e}", current_exe.display());
        }
        return Ok(current_exe);
    }

    // The binary's directory is not ours (e.g. /usr/local/bin): stage the
    // download in a private directory and let sudo copy it into place.
    let private_dir = private_temp_dir()?;
    let result = write_new_file(&private_dir, &bytes)
        .map_err(anyhow::Error::from)
        .and_then(|staged| sudo_install(&staged, &current_exe));
    let _ = std::fs::remove_dir_all(&private_dir);
    result.map(|()| current_exe)
}

#[cfg(not(feature = "self-update"))]
pub async fn install(_download_url: &str) -> Result<PathBuf> {
    anyhow::bail!("built without self-update")
}

/// A name no other process uses, for the files created below.
#[cfg(feature = "self-update")]
fn unique_name() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(".deezer-tui-update-{}-{nanos}", std::process::id())
}

/// Create a new executable file in `dir` and write `data` to it. Fails rather
/// than open anything already there, symlinks included.
#[cfg(feature = "self-update")]
fn write_new_file(dir: &Path, data: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let path = dir.join(unique_name());
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(&path)?;
    if let Err(e) = file.write_all(data).and_then(|()| file.sync_all()) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// A fresh directory only the current user can enter.
#[cfg(feature = "self-update")]
fn private_temp_dir() -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;

    let dir = std::env::temp_dir().join(unique_name());
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| anyhow::anyhow!("Cannot create a private temp directory: {e}"))?;
    Ok(dir)
}

/// Copy `staged` over `target` with `sudo install`. Re-opens /dev/tty so sudo
/// can prompt for a password even though the TUI redirected stdin/stdout.
#[cfg(feature = "self-update")]
fn sudo_install(staged: &Path, target: &Path) -> Result<()> {
    eprintln!("{}", crate::i18n::t().update_sudo_prompt);

    let tty_in = std::fs::File::open("/dev/tty")
        .map_err(|e| anyhow::anyhow!("Cannot open /dev/tty for sudo prompt: {e}"))?;
    let tty_out = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/tty")
        .map_err(|e| anyhow::anyhow!("Cannot open /dev/tty for sudo output: {e}"))?;

    let status = std::process::Command::new("sudo")
        .arg("install")
        .arg("-m")
        .arg("755")
        .arg(staged)
        .arg(target)
        .stdin(std::process::Stdio::from(tty_in))
        .stdout(std::process::Stdio::from(tty_out.try_clone()?))
        .stderr(std::process::Stdio::from(tty_out))
        .status()?;
    if !status.success() {
        anyhow::bail!("sudo install failed (exit code: {:?})", status.code());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_manager_prefixes_turn_the_offer_off() {
        for exe in [
            "/usr/bin/deezer-tui",
            "/opt/homebrew/Cellar/deezer-tui/1.0/bin/deezer-tui",
            "/usr/local/Cellar/deezer-tui/1.0/bin/deezer-tui",
            "/nix/store/abc-deezer-tui/bin/deezer-tui",
        ] {
            assert!(installed_by_package_manager(Path::new(exe)), "{exe}");
        }
        for exe in [
            "/home/me/.local/bin/deezer-tui",
            "/usr/local/bin/deezer-tui",
            "/usr/binaries/deezer-tui",
        ] {
            assert!(!installed_by_package_manager(Path::new(exe)), "{exe}");
        }
    }

    #[cfg(feature = "self-update")]
    #[test]
    fn compares_versions_numerically() {
        assert!(version_is_newer("1.10.0", "1.9.9"));
        assert!(!version_is_newer("1.9.9", "1.10.0"));
        assert!(!version_is_newer("1.2.3", "1.2.3"));
    }

    #[cfg(feature = "self-update")]
    #[test]
    fn stages_the_download_in_a_private_directory() {
        use std::os::unix::fs::PermissionsExt;

        let dir = private_temp_dir().unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        let staged = write_new_file(&dir, b"new binary").unwrap();
        assert_eq!(std::fs::read(&staged).unwrap(), b"new binary");
        assert_eq!(mode(&staged) & 0o100, 0o100, "executable");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
