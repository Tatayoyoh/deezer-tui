use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::api::models::{AlbumDetail, AudioQuality, DeezerError, PlaylistDetail, TrackData};
use crate::Config;

/// Metadata for a single offline track.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineTrack {
    pub track: TrackData,
    pub quality: AudioQuality,
}

/// Persistent index of all offline content.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OfflineIndex {
    #[serde(default)]
    pub tracks: Vec<OfflineTrack>,
    #[serde(default)]
    pub albums: Vec<AlbumDetail>,
    #[serde(default)]
    pub playlists: Vec<PlaylistDetail>,
    /// Read intact from disk: audio files it does not list are leftovers of
    /// interrupted downloads, safe to delete.
    #[serde(skip)]
    trusted: bool,
}

const INDEX_FILE: &str = "index.json";
/// Prefix of an unreadable index moved aside for manual recovery.
const SET_ASIDE_PREFIX: &str = "index.json.bad-";

impl OfflineIndex {
    /// Directory where offline data is stored.
    pub fn dir() -> Option<PathBuf> {
        Config::data_dir().map(|d| d.join("offline"))
    }

    /// Directory for audio files.
    fn tracks_dir() -> Option<PathBuf> {
        Self::dir().map(|d| d.join("tracks"))
    }

    /// Load the offline index from disk, or return empty if not found.
    pub fn load() -> Self {
        Self::dir().map_or_else(Self::default, |dir| Self::load_from(&dir))
    }

    /// An unreadable index is moved aside (`index.json.bad-<time>`) rather
    /// than left for the next save to overwrite with an empty list.
    fn load_from(dir: &Path) -> Self {
        let path = dir.join(INDEX_FILE);
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                warn!(error = %e, "Could not read the offline index");
                return Self::default();
            }
        };
        match serde_json::from_str::<Self>(&content) {
            Ok(mut index) => {
                index.trusted = true;
                index
            }
            Err(e) => {
                let secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let aside = dir.join(format!("{SET_ASIDE_PREFIX}{secs}"));
                warn!(error = %e, path = %aside.display(), "Unreadable offline index set aside");
                let _ = fs::rename(&path, &aside);
                Self::default()
            }
        }
    }

    /// Save the index to disk.
    pub fn save(&self) -> Result<(), DeezerError> {
        let dir = Self::dir()
            .ok_or_else(|| DeezerError::Api("Could not determine data directory".into()))?;
        self.save_to(&dir)
    }

    fn save_to(&self, dir: &Path) -> Result<(), DeezerError> {
        fs::create_dir_all(dir)
            .map_err(|e| DeezerError::Api(format!("Failed to create offline dir: {e}")))?;
        let content = serde_json::to_string_pretty(self)
            .map_err(|e| DeezerError::Api(format!("Failed to serialize offline index: {e}")))?;
        write_atomically(&dir.join(INDEX_FILE), content.as_bytes())
            .map_err(|e| DeezerError::Api(format!("Failed to write offline index: {e}")))
    }

    /// Delete the audio files the index does not list: downloads cut short by
    /// a logout, a profile switch or a killed daemon. Returns how many went.
    ///
    /// Does nothing unless the index was read intact from disk, nor while an
    /// unreadable index set aside may still list some of those files.
    pub fn prune_orphan_files(&self) -> usize {
        Self::dir().map_or(0, |dir| self.prune_in(&dir))
    }

    fn prune_in(&self, dir: &Path) -> usize {
        if !self.trusted {
            return 0;
        }
        let set_aside = fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(SET_ASIDE_PREFIX)
            })
        });
        if set_aside {
            warn!("Offline index set aside: leftover audio files are kept");
            return 0;
        }
        let keep: HashSet<&str> = self
            .tracks
            .iter()
            .map(|t| t.track.track_id.as_str())
            .chain(
                self.albums
                    .iter()
                    .flat_map(|a| &a.tracks)
                    .map(|t| t.track_id.as_str()),
            )
            .chain(
                self.playlists
                    .iter()
                    .flat_map(|p| &p.tracks)
                    .map(|t| t.track_id.as_str()),
            )
            .collect();
        let Ok(entries) = fs::read_dir(dir.join("tracks")) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let orphan = match name.strip_suffix(".audio") {
                Some(track_id) => !keep.contains(track_id),
                None => name.ends_with(".audio.tmp"),
            };
            if orphan && fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        removed
    }

    /// Save audio data to disk for a track.
    pub fn save_track_audio(track_id: &str, audio_data: &[u8]) -> Result<(), DeezerError> {
        let dir = Self::tracks_dir()
            .ok_or_else(|| DeezerError::Api("Could not determine data directory".into()))?;
        fs::create_dir_all(&dir)
            .map_err(|e| DeezerError::Api(format!("Failed to create tracks dir: {e}")))?;

        let path = dir.join(format!("{track_id}.audio"));
        write_atomically(&path, audio_data)
            .map_err(|e| DeezerError::Api(format!("Failed to write track audio: {e}")))
    }

    /// Load audio data from disk for a track.
    pub fn load_track_audio(track_id: &str) -> Result<Vec<u8>, DeezerError> {
        let dir = Self::tracks_dir()
            .ok_or_else(|| DeezerError::Api("Could not determine data directory".into()))?;
        let path = dir.join(format!("{track_id}.audio"));
        fs::read(&path).map_err(|e| DeezerError::Api(format!("Failed to read track audio: {e}")))
    }

    /// Remove a track's audio file from disk.
    fn remove_track_file(track_id: &str) {
        if let Some(dir) = Self::tracks_dir() {
            let _ = fs::remove_file(dir.join(format!("{track_id}.audio")));
        }
    }

    /// Check if a track is in the offline index.
    pub fn has_track(&self, track_id: &str) -> bool {
        self.tracks.iter().any(|t| t.track.track_id == track_id)
    }

    /// Add a track to the index (no-op if already present).
    pub fn add_track(&mut self, track: TrackData, quality: AudioQuality) {
        if !self.has_track(&track.track_id) {
            self.tracks.push(OfflineTrack { track, quality });
        }
    }

    /// Remove a track from the index and delete its audio file. Downloaded
    /// albums and playlists drop it too, so they never list a track whose audio
    /// is gone.
    pub fn remove_track(&mut self, track_id: &str) {
        Self::remove_track_file(track_id);
        self.tracks.retain(|t| t.track.track_id != track_id);
        for album in &mut self.albums {
            album.tracks.retain(|t| t.track_id != track_id);
            album.nb_tracks = album.tracks.len() as u64;
        }
        for playlist in &mut self.playlists {
            playlist.tracks.retain(|t| t.track_id != track_id);
            playlist.nb_tracks = playlist.tracks.len() as u64;
        }
    }

    /// Check if an album is in the offline index.
    pub fn has_album(&self, album_id: &str) -> bool {
        self.albums.iter().any(|a| a.album_id == album_id)
    }

    /// Add an album to the index (no-op if already present).
    pub fn add_album(&mut self, album: AlbumDetail) {
        if !self.has_album(&album.album_id) {
            self.albums.push(album);
        }
    }

    /// Remove an album and all its tracks from the index and disk.
    pub fn remove_album(&mut self, album_id: &str) {
        let track_ids = self
            .albums
            .iter()
            .find(|a| a.album_id == album_id)
            .map(|a| a.tracks.iter().map(|t| t.track_id.clone()).collect())
            .unwrap_or_else(Vec::new);
        self.albums.retain(|a| a.album_id != album_id);
        for track_id in &track_ids {
            self.remove_orphan_track(track_id);
        }
    }

    /// Check if a playlist is in the offline index.
    pub fn has_playlist(&self, playlist_id: &str) -> bool {
        self.playlists.iter().any(|p| p.playlist_id == playlist_id)
    }

    /// Add a playlist to the index, replacing any previous copy so a re-download
    /// picks up tracks added from another device.
    pub fn add_playlist(&mut self, playlist: PlaylistDetail) {
        self.playlists
            .retain(|p| p.playlist_id != playlist.playlist_id);
        self.playlists.push(playlist);
    }

    /// Remove a playlist and its tracks from the index and disk.
    pub fn remove_playlist(&mut self, playlist_id: &str) {
        let track_ids = self
            .playlists
            .iter()
            .find(|p| p.playlist_id == playlist_id)
            .map(|p| p.tracks.iter().map(|t| t.track_id.clone()).collect())
            .unwrap_or_else(Vec::new);
        self.playlists.retain(|p| p.playlist_id != playlist_id);
        for track_id in &track_ids {
            self.remove_orphan_track(track_id);
        }
    }

    /// Drop a track from the index and disk unless another offline album or
    /// playlist still needs it.
    fn remove_orphan_track(&mut self, track_id: &str) {
        let still_used = self
            .albums
            .iter()
            .any(|a| a.tracks.iter().any(|t| t.track_id == track_id))
            || self
                .playlists
                .iter()
                .any(|p| p.tracks.iter().any(|t| t.track_id == track_id));
        if still_used {
            return;
        }
        Self::remove_track_file(track_id);
        self.tracks.retain(|t| t.track.track_id != track_id);
    }

    /// Get all offline track IDs (for UI indicators).
    pub fn track_ids(&self) -> Vec<String> {
        self.tracks
            .iter()
            .map(|t| t.track.track_id.clone())
            .collect()
    }
}

/// Write through a temporary file then rename it over `path`, so a crash
/// mid-write never leaves `path` truncated.
fn write_atomically(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory under the system temp dir, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "deezer-offline-{name}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(dir.join("tracks")).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn track(id: &str) -> TrackData {
        serde_json::from_value(serde_json::json!({"SNG_ID": id, "SNG_TITLE": "T", "ART_NAME": "A"}))
            .unwrap()
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn saved_index_loads_back_trusted() {
        let dir = TempDir::new("roundtrip");
        let mut index = OfflineIndex::default();
        index.add_track(track("1"), AudioQuality::Mp3_128);
        index.save_to(&dir.0).unwrap();
        let loaded = OfflineIndex::load_from(&dir.0);
        assert!(loaded.trusted);
        assert!(loaded.has_track("1"));
        assert_eq!(files(&dir.0), ["index.json", "tracks"]);
    }

    #[test]
    fn unreadable_index_is_set_aside_and_blocks_pruning() {
        let dir = TempDir::new("corrupt");
        fs::write(dir.0.join(INDEX_FILE), "{ not json").unwrap();
        fs::write(dir.0.join("tracks/1.audio"), b"x").unwrap();
        let index = OfflineIndex::load_from(&dir.0);
        assert!(!index.trusted);
        assert!(index.tracks.is_empty());
        let names = files(&dir.0);
        assert!(
            names.iter().any(|n| n.starts_with(SET_ASIDE_PREFIX)),
            "{names:?}"
        );
        assert!(!names.contains(&INDEX_FILE.to_owned()));

        // Even once a new index is written, the set-aside one may still list
        // the leftover files: keep them.
        let mut fresh = index;
        fresh.trusted = true;
        assert_eq!(fresh.prune_in(&dir.0), 0);
        assert_eq!(files(&dir.0.join("tracks")), ["1.audio"]);
    }

    #[test]
    fn prunes_only_unlisted_audio_files() {
        let dir = TempDir::new("prune");
        let mut index = OfflineIndex::default();
        index.add_track(track("1"), AudioQuality::Mp3_128);
        for name in ["1.audio", "2.audio", "3.audio.tmp", "notes.txt"] {
            fs::write(dir.0.join("tracks").join(name), b"x").unwrap();
        }
        // Not read from disk: nothing is known to be a leftover.
        assert_eq!(index.prune_in(&dir.0), 0);
        index.trusted = true;
        assert_eq!(index.prune_in(&dir.0), 2);
        assert_eq!(files(&dir.0.join("tracks")), ["1.audio", "notes.txt"]);
    }
}
