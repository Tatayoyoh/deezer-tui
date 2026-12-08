use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use deezer_core::api::models::{
    AlbumData, AlbumDetail, ArtistDetail, ArtistSubTab, AudioQuality, DisplayItem, GenreDetail,
    PlaylistData, PlaylistDetail, TrackData,
};
use deezer_core::offline::OfflineTrack;
use deezer_core::player::eq::EqSettings;
use deezer_core::player::state::{PlaybackStatus, RepeatMode};

/// Display order of the playlist detail modal's tracks, cycled with `o`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlaylistSort {
    /// The playlist's own order.
    #[default]
    Default,
    /// Most recently added first (`DATE_ADD`).
    RecentlyAdded,
    Title,
    Artist,
    Album,
    Duration,
}

/// Commands sent from the TUI client to the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Command {
    /// Request a full state snapshot.
    GetSnapshot,
    /// Login with ARL token.
    Login { arl: String },
    /// Select one of the profiles offered after a Family login.
    SelectFamilyProfile { profile_id: u64 },
    /// Retry login without the remembered Family profile.
    ChooseFamilyProfile,
    /// From the main screen: drop the current profile's state and show the
    /// Family profile picker again, keeping the ARL.
    SwitchFamilyProfile,
    /// Search for tracks.
    Search { query: String },
    /// Play track at index from search results.
    PlayFromSearch { index: usize },
    /// Play track at index from favorites.
    PlayFromFavorites { index: usize },
    /// Toggle play/pause.
    TogglePause,
    /// Next track in queue.
    NextTrack,
    /// Previous track in queue.
    PrevTrack,
    /// Set volume (0.0 - 1.0).
    SetVolume { volume: f32 },
    /// Seek forward by a number of seconds in the current track.
    SeekForward { secs: u64 },
    /// Seek backward by a number of seconds in the current track.
    SeekBackward { secs: u64 },
    /// Seek to an absolute position (seconds) in the current track.
    SeekAbsolute { secs: u64 },
    /// Stop playback entirely (clears current track, resets position).
    Stop,
    /// Toggle shuffle mode.
    ToggleShuffle,
    /// Cycle repeat mode (Off -> Queue -> Track -> Off).
    CycleRepeat,
    /// Load favorites from Deezer.
    LoadFavorites,
    /// Navigate list selection up.
    SelectUp,
    /// Navigate list selection down.
    SelectDown,
    /// Switch to next tab.
    NextTab,
    /// Switch to previous tab.
    PrevTab,
    /// Switch to next category within current tab.
    NextCategory,
    /// Switch to previous category within current tab.
    PrevCategory,
    /// Switch directly to a tab (mouse click on the tab bar).
    SetTab { tab: ActiveTab },
    /// Switch directly to a category of the current tab, by index into its
    /// `ALL` list (mouse click on the category menu).
    SetCategory { index: usize },
    /// Set the current tab's list selection directly (mouse click on a row).
    SelectIndex { index: usize },
    /// Play favorites in shuffle mode.
    ShuffleFavorites,
    /// Add a track to favorites.
    AddFavorite { track_id: String },
    /// Remove a track from favorites.
    RemoveFavorite { track_id: String },
    /// Add an artist to favorites.
    AddFavoriteArtist { artist_id: String },
    /// Remove an artist from favorites.
    RemoveFavoriteArtist { artist_id: String },
    /// Add an album to favorites.
    AddFavoriteAlbum { album_id: String },
    /// Remove an album from favorites.
    RemoveFavoriteAlbum { album_id: String },
    /// Request the user's playlists (for playlist picker).
    RequestPlaylists,
    /// Add a track to a playlist.
    AddToPlaylist {
        playlist_id: String,
        track_id: String,
    },
    /// Remove a track from a playlist (requires user to own the playlist).
    RemoveFromPlaylist {
        playlist_id: String,
        track_id: String,
    },
    /// Create a new playlist and add a track to it.
    CreatePlaylistAndAdd { title: String, track_id: String },
    /// Rename an existing playlist.
    RenamePlaylist {
        playlist_id: String,
        new_title: String,
    },
    /// Delete a playlist (owner only).
    DeletePlaylist { playlist_id: String },
    /// Mark a track as disliked (don't recommend).
    DislikeTrack { track_id: String },
    /// Insert a track to play next in the queue.
    PlayNext { track: TrackData },
    /// Append a track to the end of the queue.
    AddToQueue { track: TrackData },
    /// Start a mix inspired by a track.
    StartMix { track_id: String },
    /// Start Deezer Flow (personalized radio).
    StartFlow,
    /// Jump to and play a specific track in the queue by index.
    PlayFromQueue { index: usize },
    /// Remove a track from the queue by index.
    RemoveFromQueue { index: usize },
    /// Load album detail (tracks, metadata).
    GetAlbumDetail { album_id: String },
    /// Play a track from the album detail view.
    PlayFromAlbum { index: usize },
    /// Load artist detail (top tracks, albums).
    GetArtistDetail { artist_id: String },
    /// Play a track from the artist detail top tracks.
    PlayFromArtist { index: usize },
    /// Open an album from the artist detail albums list.
    OpenArtistAlbum { index: usize },
    /// Load playlist detail (tracks, metadata).
    GetPlaylistDetail { playlist_id: String },
    /// Play a track from the playlist detail view. `order` is the playlist's
    /// display order (track indices) when the user sorted it, so the queue
    /// follows what is on screen; empty means the playlist's own order.
    PlayFromPlaylist {
        index: usize,
        #[serde(default)]
        order: Vec<usize>,
    },
    /// Load a podcast show's episode list.
    GetShowDetail { show_id: String },
    /// Logout — clear ARL, return to login screen.
    Logout,
    /// Load radio stations from Deezer.
    LoadRadios,
    /// Play the selected radio station's tracks.
    PlayFromRadio { index: usize },
    /// Load the mood channels list from Deezer.
    LoadMoods,
    /// Play the selected mood (resolves tracks via the API).
    PlayFromMood { index: usize },
    /// Load music genres/categories from Deezer.
    LoadGenres,
    /// Load the detail (chart + radios) of a specific genre.
    GetGenreDetail { genre_id: u64, name: String },
    /// Play a track from the genre detail Tracks sub-tab.
    PlayFromGenreTrack { index: usize },
    /// Play a radio from the genre detail Radios sub-tab.
    PlayFromGenreRadio { index: usize },
    /// Download a track for offline mode.
    DownloadOffline { track: TrackData },
    /// Download an entire album for offline mode.
    DownloadAlbumOffline { album_id: String },
    /// Download an entire playlist for offline mode.
    DownloadPlaylistOffline { playlist_id: String },
    /// Remove a track from offline storage.
    RemoveOfflineTrack { track_id: String },
    /// Remove an album from offline storage.
    RemoveOfflineAlbum { album_id: String },
    /// Remove a playlist from offline storage.
    RemoveOfflinePlaylist { playlist_id: String },
    /// Play a track from offline storage.
    PlayFromOffline { index: usize },
    /// Play a track from an offline album (queue = album tracks).
    PlayOfflineAlbum {
        album_id: String,
        track_index: usize,
    },
    /// Play a track from an offline playlist (queue = playlist tracks).
    PlayOfflinePlaylist {
        playlist_id: String,
        track_index: usize,
    },
    /// Push a navigation overlay onto the daemon-side stack.
    PushNavOverlay(NavOverlay),
    /// Pop the top navigation overlay from the daemon-side stack.
    PopNavOverlay,
    /// Clear the entire navigation overlay stack (e.g. when entering a new top-level detail).
    ClearNavOverlayStack,
    /// Remember the client's cursors and filters for the next reconnection.
    SaveViewMemory { memory: Box<ViewMemory> },
    /// Change the preferred audio quality (persisted to config). Takes effect on next track.
    SetQuality { quality: AudioQuality },
    /// Replace the equalizer settings (applied live, persisted to config).
    SetEqualizer { settings: EqSettings },
    /// Graceful shutdown — daemon exits.
    Shutdown,
}

/// Client-side view state (cursors, sub-tabs, filters) the daemon keeps so a
/// reopened window shows the same page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewMemory {
    pub search_input: String,
    pub favorites_filter: String,
    pub favorites_selected: usize,
    pub moods_selected: usize,
    pub radio_filter: String,
    pub radios_selected: usize,
    pub genres_filter: String,
    pub genres_selected: usize,
    pub offline_filter: String,
    pub offline_selected: usize,
    pub album_selected: usize,
    pub artist_selected: usize,
    pub artist_sub_tab: ArtistSubTab,
    pub playlist_filter: String,
    pub playlist_sort: PlaylistSort,
    /// One entry per open genre or playlist page, bottom of the stack first.
    pub pages: Vec<PageMemory>,
}

/// Position within a genre or playlist page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageMemory {
    pub sub_tab: GenreDetailSubTab,
    pub selected: usize,
}

/// Navigation overlays that are persisted in the daemon across client reconnections.
/// Only content-detail views that correspond to loaded daemon data belong here.
/// Pure UI overlays (Help, Settings, WaitingList, etc.) stay client-side only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavOverlay {
    ArtistDetail,
    AlbumDetail { from_artist: bool },
    PlaylistDetail,
    GenreDetail,
}

/// Sub-categories within the GenreDetail overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GenreDetailSubTab {
    #[default]
    Tracks,
    NewReleases,
    Albums,
    Artists,
    Playlists,
    Radios,
}

impl GenreDetailSubTab {
    pub const ALL: [Self; 6] = [
        Self::Tracks,
        Self::NewReleases,
        Self::Albums,
        Self::Artists,
        Self::Playlists,
        Self::Radios,
    ];

    pub fn next(&self) -> Self {
        let all = Self::ALL;
        let idx = all.iter().position(|c| c == self).unwrap_or(0);
        all[(idx + 1) % all.len()]
    }

    pub fn prev(&self) -> Self {
        let all = Self::ALL;
        let idx = all.iter().position(|c| c == self).unwrap_or(0);
        all[(idx + all.len() - 1) % all.len()]
    }
}

/// Messages sent from the daemon to the TUI client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerMessage {
    /// Full state snapshot.
    Snapshot(DaemonSnapshot),
    /// Error message.
    Error(String),
}

/// Screen the daemon is on (login vs main).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Screen {
    #[default]
    Login,
    Main,
}

/// Active tab in main view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ActiveTab {
    #[default]
    Search,
    Favorites,
    Explore,
    Downloads,
}

/// Sub-categories within the Explore tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ExploreCategory {
    #[default]
    Moods,
    Categories,
    Radios,
    Discovery,
}

impl ExploreCategory {
    pub const ALL: [Self; 4] = [Self::Moods, Self::Categories, Self::Radios, Self::Discovery];
}

/// A music genre/category for display.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GenreItem {
    pub id: u64,
    pub name: String,
}

/// Search category filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SearchCategory {
    /// Mixed results of every type (top result first).
    #[default]
    All,
    Track,
    Artist,
    Album,
    Playlist,
    Podcast,
    Episode,
    Profile,
}

impl SearchCategory {
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Track,
        Self::Artist,
        Self::Album,
        Self::Playlist,
        Self::Podcast,
        Self::Episode,
        Self::Profile,
    ];

    /// API section key used in deezer.pageSearch response.
    pub fn api_key(&self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Track => "TRACK",
            Self::Artist => "ARTIST",
            Self::Album => "ALBUM",
            Self::Playlist => "PLAYLIST",
            Self::Podcast => "SHOW",
            Self::Episode => "EPISODE",
            Self::Profile => "USER",
        }
    }
}

/// Favorites category filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FavoritesCategory {
    #[default]
    RecentlyPlayed,
    Tracks,
    Artists,
    Albums,
    Playlists,
    Following,
}

impl FavoritesCategory {
    pub const ALL: [Self; 6] = [
        Self::RecentlyPlayed,
        Self::Tracks,
        Self::Artists,
        Self::Albums,
        Self::Playlists,
        Self::Following,
    ];
}

/// Offline content category filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OfflineCategory {
    #[default]
    Tracks,
    Albums,
    Playlists,
}

impl OfflineCategory {
    pub const ALL: [Self; 3] = [Self::Tracks, Self::Albums, Self::Playlists];
}

/// A radio station item for display.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RadioItem {
    pub id: u64,
    pub title: String,
}

/// A mood channel item for display in the Explore > Moods tab.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MoodEntry {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub radio_id: Option<u64>,
}

/// Complete state snapshot sent from daemon to client.
/// All fields use `#[serde(default)]` for forward/backward compatibility
/// when daemon and client are running different binary versions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonSnapshot {
    #[serde(default)]
    pub screen: Screen,
    #[serde(default)]
    pub active_tab: ActiveTab,

    // Player state
    #[serde(default)]
    pub status: PlaybackStatus,
    #[serde(default)]
    pub current_track: Option<TrackData>,
    #[serde(default)]
    pub quality: AudioQuality,
    #[serde(default)]
    pub position_secs: u64,
    #[serde(default)]
    pub duration_secs: u64,
    #[serde(default = "default_volume")]
    pub volume: f32,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: RepeatMode,
    #[serde(default)]
    pub equalizer: EqSettings,

    // Queue
    #[serde(default)]
    pub queue: Vec<TrackData>,
    #[serde(default)]
    pub queue_index: usize,

    // Search
    #[serde(default)]
    pub search_results: Vec<TrackData>,
    #[serde(default)]
    pub search_selected: usize,
    #[serde(default)]
    pub search_loading: bool,
    #[serde(default)]
    pub search_category: SearchCategory,
    #[serde(default)]
    pub search_display: Vec<DisplayItem>,

    // Favorites
    #[serde(default)]
    pub favorites: Vec<TrackData>,
    #[serde(default)]
    pub favorites_selected: usize,
    #[serde(default)]
    pub favorites_loading: bool,
    #[serde(default)]
    pub favorites_category: FavoritesCategory,
    #[serde(default)]
    pub favorites_display: Vec<DisplayItem>,
    /// IDs of tracks in the user's favorites (Loved Tracks).
    #[serde(default)]
    pub favorite_track_ids: Vec<String>,
    /// IDs of artists in the user's favorites.
    #[serde(default)]
    pub favorite_artist_ids: Vec<String>,
    /// IDs of albums in the user's favorites.
    #[serde(default)]
    pub favorite_album_ids: Vec<String>,

    // Offline
    #[serde(default)]
    pub offline_category: OfflineCategory,
    #[serde(default)]
    pub offline_tracks: Vec<OfflineTrack>,
    #[serde(default)]
    pub offline_albums: Vec<AlbumDetail>,
    #[serde(default)]
    pub offline_playlists: Vec<PlaylistDetail>,
    #[serde(default)]
    pub offline_selected: usize,
    #[serde(default)]
    pub offline_loading: bool,
    /// IDs of tracks available offline (for UI indicators in other tabs).
    #[serde(default)]
    pub offline_track_ids: Vec<String>,

    // Explore tab
    #[serde(default)]
    pub explore_category: ExploreCategory,
    #[serde(default)]
    pub new_releases: Vec<AlbumData>,
    #[serde(default)]
    pub new_releases_selected: usize,
    #[serde(default)]
    pub new_releases_loading: bool,
    #[serde(default)]
    pub new_releases_error: bool,

    // Radios
    #[serde(default)]
    pub radios: Vec<RadioItem>,
    #[serde(default)]
    pub radios_selected: usize,
    #[serde(default)]
    pub radios_loading: bool,

    // Moods
    #[serde(default)]
    pub moods: Vec<MoodEntry>,
    #[serde(default)]
    pub moods_selected: usize,
    #[serde(default)]
    pub moods_loading: bool,

    // Genres / Categories
    #[serde(default)]
    pub genres: Vec<GenreItem>,
    #[serde(default)]
    pub genres_selected: usize,
    #[serde(default)]
    pub genres_loading: bool,

    // Playlists (for playlist picker in popup menu)
    #[serde(default)]
    pub playlists: Vec<PlaylistData>,

    // Album detail
    #[serde(default)]
    pub album_detail: Option<AlbumDetail>,
    #[serde(default)]
    pub album_detail_selected: usize,
    #[serde(default)]
    pub album_detail_loading: bool,

    // Artist detail
    #[serde(default)]
    pub artist_detail: Option<ArtistDetail>,
    #[serde(default)]
    pub artist_detail_selected: usize,
    #[serde(default)]
    pub artist_detail_loading: bool,
    #[serde(default)]
    pub artist_detail_sub_tab: ArtistSubTab,

    // Playlist detail
    #[serde(default)]
    pub playlist_detail: Option<PlaylistDetail>,
    #[serde(default)]
    pub playlist_detail_selected: usize,
    #[serde(default)]
    pub playlist_detail_loading: bool,

    // Genre detail
    #[serde(default)]
    pub genre_detail: Option<GenreDetail>,
    #[serde(default)]
    pub genre_detail_loading: bool,

    // Navigation overlay stack (persisted across reconnections)
    #[serde(default)]
    pub nav_overlay: Option<NavOverlay>,
    #[serde(default)]
    pub nav_overlay_stack: Vec<NavOverlay>,
    #[serde(default)]
    pub view_memory: ViewMemory,

    // UI hints
    #[serde(default)]
    pub status_msg: Option<String>,
    #[serde(default)]
    pub login_error: Option<String>,
    #[serde(default)]
    pub login_loading: bool,
    #[serde(default)]
    pub family_profiles: Vec<deezer_core::api::models::FamilyProfile>,
    /// The login error came from a Family profile login: `p` can retry with
    /// the administrator's ARL to pick another profile.
    #[serde(default)]
    pub family_profile_retry: bool,
    /// The ARL can switch between at least two Deezer Family profiles:
    /// Settings offers "Change profile".
    #[serde(default)]
    pub family_switchable: bool,
    /// Profile in use before Settings → Change profile: `Esc` in the picker
    /// goes back to it.
    #[serde(default)]
    pub family_profile_previous: Option<u64>,
    #[serde(default)]
    pub user_name: Option<String>,
    #[serde(default)]
    pub is_offline: bool,
}

fn default_volume() -> f32 {
    0.8
}

impl Default for DaemonSnapshot {
    fn default() -> Self {
        Self {
            screen: Screen::Login,
            active_tab: ActiveTab::Search,
            status: PlaybackStatus::Stopped,
            current_track: None,
            quality: AudioQuality::Mp3_128,
            position_secs: 0,
            duration_secs: 0,
            volume: 0.8,
            shuffle: false,
            repeat: RepeatMode::Off,
            equalizer: EqSettings::default(),
            queue: Vec::new(),
            queue_index: 0,
            search_results: Vec::new(),
            search_selected: 0,
            search_loading: false,
            search_category: SearchCategory::default(),
            search_display: Vec::new(),
            favorites: Vec::new(),
            favorites_selected: 0,
            favorites_loading: false,
            favorites_category: FavoritesCategory::default(),
            favorites_display: Vec::new(),
            favorite_track_ids: Vec::new(),
            favorite_artist_ids: Vec::new(),
            favorite_album_ids: Vec::new(),
            offline_category: OfflineCategory::default(),
            offline_tracks: Vec::new(),
            offline_albums: Vec::new(),
            offline_playlists: Vec::new(),
            offline_selected: 0,
            offline_loading: false,
            offline_track_ids: Vec::new(),
            explore_category: ExploreCategory::default(),
            new_releases: Vec::new(),
            new_releases_selected: 0,
            new_releases_loading: false,
            new_releases_error: false,
            radios: Vec::new(),
            radios_selected: 0,
            radios_loading: false,
            moods: Vec::new(),
            moods_selected: 0,
            moods_loading: false,
            genres: Vec::new(),
            genres_selected: 0,
            genres_loading: false,
            playlists: Vec::new(),
            album_detail: None,
            album_detail_selected: 0,
            album_detail_loading: false,
            artist_detail: None,
            artist_detail_selected: 0,
            artist_detail_loading: false,
            artist_detail_sub_tab: ArtistSubTab::default(),
            playlist_detail: None,
            playlist_detail_selected: 0,
            playlist_detail_loading: false,
            genre_detail: None,
            genre_detail_loading: false,
            nav_overlay: None,
            nav_overlay_stack: Vec::new(),
            view_memory: ViewMemory::default(),
            status_msg: None,
            login_error: None,
            login_loading: false,
            family_profiles: Vec::new(),
            family_profile_retry: false,
            family_switchable: false,
            family_profile_previous: None,
            user_name: None,
            is_offline: false,
        }
    }
}

/// Get the Unix socket path for daemon IPC.
pub fn socket_path() -> PathBuf {
    deezer_core::Config::dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("daemon.sock")
}

/// Get the PID file path for the daemon process.
pub fn pid_path() -> PathBuf {
    deezer_core::Config::dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("daemon.pid")
}

/// Send a line-delimited JSON message over a Unix stream.
pub async fn send_line<T: Serialize>(stream: &mut UnixStream, msg: &T) -> std::io::Result<()> {
    let mut json = serde_json::to_string(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    json.push('\n');
    stream.write_all(json.as_bytes()).await?;
    stream.flush().await
}

/// Read a line-delimited JSON message from a buffered reader.
pub async fn read_line<T: for<'de> Deserialize<'de>, R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> std::io::Result<Option<T>> {
    let mut line = String::new();
    let n = reader.read_line(&mut line).await?;
    if n == 0 {
        return Ok(None); // EOF — peer disconnected
    }
    let msg = serde_json::from_str(&line)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(Some(msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> ViewMemory {
        ViewMemory {
            search_input: "daft punk".into(),
            moods_selected: 2,
            radio_filter: "jazz".into(),
            radios_selected: 1,
            genres_filter: "rock".into(),
            genres_selected: 2,
            favorites_selected: 3,
            artist_sub_tab: ArtistSubTab::default(),
            playlist_sort: PlaylistSort::Title,
            pages: vec![
                PageMemory {
                    sub_tab: GenreDetailSubTab::NewReleases,
                    selected: 4,
                },
                PageMemory {
                    selected: 7,
                    ..PageMemory::default()
                },
            ],
            ..ViewMemory::default()
        }
    }

    #[test]
    fn saved_view_survives_the_socket_both_ways() {
        let line = serde_json::to_string(&Command::SaveViewMemory {
            memory: Box::new(memory()),
        })
        .unwrap();
        let Command::SaveViewMemory { memory: sent } = serde_json::from_str(&line).unwrap() else {
            panic!("not SaveViewMemory: {line}");
        };
        assert_eq!(*sent, memory());

        let snap = ServerMessage::Snapshot(DaemonSnapshot {
            view_memory: memory(),
            ..DaemonSnapshot::default()
        });
        let line = serde_json::to_string(&snap).unwrap();
        let ServerMessage::Snapshot(back) = serde_json::from_str(&line).unwrap() else {
            panic!("not a snapshot: {line}");
        };
        assert_eq!(back.view_memory, memory());
    }

    #[test]
    fn snapshot_from_a_daemon_without_view_memory_still_parses() {
        let mut json = serde_json::to_value(DaemonSnapshot::default()).unwrap();
        json.as_object_mut().unwrap().remove("view_memory");
        let snap: DaemonSnapshot = serde_json::from_value(json).unwrap();
        assert_eq!(snap.view_memory, ViewMemory::default());

        // A partial memory (older client, fewer fields) keeps the defaults.
        let partial: ViewMemory = serde_json::from_str(r#"{"search_input":"x"}"#).unwrap();
        assert_eq!(partial.search_input, "x");
        assert!(partial.pages.is_empty());

        let partial_page: PageMemory = serde_json::from_str(r#"{"selected":5}"#).unwrap();
        assert_eq!(partial_page.sub_tab, GenreDetailSubTab::default());
        assert_eq!(partial_page.selected, 5);
    }
}
