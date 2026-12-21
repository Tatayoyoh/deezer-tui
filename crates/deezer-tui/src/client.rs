use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::cursor::Show;
use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
};
use crossterm::ExecutableCommand;
use ratatui::prelude::*;
use ratatui::widgets::TableState;
use ratatui::Terminal;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tracing::debug;

use deezer_core::api::models::{
    AlbumData, AlbumDetail, ArtistDetail, ArtistSubTab, AudioQuality, DisplayItem, ItemKind,
    PlaylistData, PlaylistDetail, TrackData,
};
use deezer_core::config::Config;
use deezer_core::player::eq::{EqPreset, EqSettings, EQ_BAND_COUNT};
use deezer_core::player::state::{PlaybackStatus, RepeatMode};

use crate::i18n::{self, t, Locale};
use crate::release_notes::{self, NoteLine};
use crate::self_update;
use deezer_core::offline::OfflineTrack;

pub use crate::protocol::PlaylistSort;
use crate::protocol::{
    pid_path, read_line, socket_path, ActiveTab, Command, DaemonSnapshot, ExploreCategory,
    FavoritesCategory, GenreDetailSubTab, GenreItem, MoodEntry, NavOverlay, OfflineCategory,
    PageMemory, RadioItem, Screen, SearchCategory, ServerMessage, ViewMemory,
};
use crate::terminal_text::sanitize;
use crate::theme::{Theme, ThemeId};
use crate::ui;
use crate::ui::palette::{self, PaletteAction};
use crate::ui::queue_panel;
use crate::ui::sidebar::SidebarItem;
use deezer_core::api::models::GenreDetail;

const TICK_RATE: Duration = Duration::from_millis(50);

/// Two left clicks on the same row within this delay count as a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Upper bound on the steps taken to walk a modal's cursor to a clicked option.
const MAX_MODAL_OPTIONS: usize = 64;

/// True when a key event clears the entire text input (`Alt+Backspace` or `Ctrl+U`).
fn is_clear_input_key(key: KeyEvent) -> bool {
    (key.code == KeyCode::Backspace && key.modifiers.contains(KeyModifiers::ALT))
        || (key.code == KeyCode::Char('u') && key.modifiers.contains(KeyModifiers::CONTROL))
}

/// Selectable entries in the Settings overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsEntry {
    Shortcuts,
    Themes,
    Quality,
    Equalizer,
    Language,
    VimKeys,
    Layout,
    ChristmasSnow,
    Logout,
    Background,
    Quit,
}

/// UI layout mode, persisted in `config.json` (`"modern"` or `"classic"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LayoutMode {
    /// Collapsible vertical sidebar + compact 1-line headers (auto-collapses to
    /// breadcrumb on narrow terminals).
    #[default]
    Modern,
    /// Original horizontal tab bar + horizontal category sub-tabs.
    Classic,
}

impl LayoutMode {
    pub fn from_config(value: Option<&str>) -> Self {
        match value {
            Some("classic") => Self::Classic,
            _ => Self::Modern,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Modern => "modern",
            Self::Classic => "classic",
        }
    }

    pub fn is_modern(self) -> bool {
        self == Self::Modern
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Modern => Self::Classic,
            Self::Classic => Self::Modern,
        }
    }
}

/// Input mode for the client (typing in search/login vs normal navigation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Typing,
}

/// Sub-mode for the login screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginMode {
    /// Default: shows a "Login" button (Enter = browser login, w = ARL input).
    Button,
    /// ARL text input (Enter = submit ARL, Esc = back to Button).
    ArlInput,
}

// --- Popup menu types ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopupAction {
    Header,
    ToggleFavorite,
    ToggleFavoriteArtist,
    ToggleFavoriteAlbum,
    AddToPlaylist,
    RemoveFromPlaylist,
    DownloadOffline,
    /// Download a whole album/playlist for offline mode.
    DownloadContainerOffline,
    /// Drop the targeted track/album/playlist from offline storage.
    RemoveOffline,
    DislikeTrack,
    PlayNext,
    AddToQueue,
    MixFromTrack,
    Share,
    TrackInfo,
    ViewAlbum,
    ViewArtist,
    RenamePlaylist,
    DeletePlaylist,
}

/// What the popup menu is operating on.
#[derive(Debug, Clone)]
pub enum PopupTarget {
    /// Boxed: `TrackData` dwarfs the other variants.
    Track(Box<TrackData>),
    Artist {
        artist_id: String,
        name: String,
    },
    Album {
        album_id: String,
        title: String,
        artist: String,
    },
    Playlist {
        playlist_id: String,
        title: String,
        nb_songs: u64,
    },
}

#[derive(Debug, Clone)]
pub struct PopupMenuItem {
    pub label: String,
    pub action: PopupAction,
    pub is_header: bool,
}

#[derive(Debug, Clone)]
pub enum SubMenu {
    PlaylistPicker {
        playlists: Vec<PlaylistData>,
        selected: usize,
        loading: bool,
        /// Fuzzy filter text typed with `/`; empty means unfiltered.
        filter_input: String,
        /// Whether the filter input box is currently capturing keystrokes.
        filter_typing: bool,
    },
    TrackInfo,
    /// Inline text input shown inside the playlist picker for creating a new
    /// playlist + adding the current track to it.
    CreatePlaylistInput {
        name: String,
        cursor: usize,
    },
    /// Modal text input shown for renaming a playlist (popup target = Playlist).
    RenamePlaylistInput {
        name: String,
        cursor: usize,
    },
    /// Yes/no confirmation for deleting a non-empty playlist.
    /// `confirm_yes` tracks which button is highlighted (true = Yes, false = No).
    ConfirmDeletePlaylist {
        confirm_yes: bool,
    },
    /// Yes/no confirmation for removing a track from favorites while in Favorites tab.
    ConfirmRemoveFavorite {
        confirm_yes: bool,
    },
}

#[derive(Debug, Clone)]
pub struct PopupMenu {
    pub title: Option<String>,
    pub items: Vec<PopupMenuItem>,
    pub selected: usize,
    pub target: PopupTarget,
    pub is_favorite: bool,
    pub sub_menu: Option<SubMenu>,
    /// When the popup is opened from inside a playlist detail view, this carries
    /// the playlist's id so actions like `RemoveFromPlaylist` know the context.
    pub playlist_context: Option<String>,
}

impl PopupMenu {
    /// Get the track if this popup targets a track.
    pub fn track(&self) -> Option<&TrackData> {
        match &self.target {
            PopupTarget::Track(t) => Some(t),
            _ => None,
        }
    }

    /// Build the full menu (for `x` key on a selected track in a list).
    fn full(track: TrackData, is_favorite: bool) -> Self {
        let s = t();
        let fav_label = if is_favorite {
            s.remove_from_favorites
        } else {
            s.add_to_favorites
        };
        let items = vec![
            PopupMenuItem {
                label: s.menu_manage.into(),
                action: PopupAction::Header,
                is_header: true,
            },
            PopupMenuItem {
                label: fav_label.into(),
                action: PopupAction::ToggleFavorite,
                is_header: false,
            },
            PopupMenuItem {
                label: s.add_to_playlist.into(),
                action: PopupAction::AddToPlaylist,
                is_header: false,
            },
            PopupMenuItem {
                label: s.download_for_offline.into(),
                action: PopupAction::DownloadOffline,
                is_header: false,
            },
            PopupMenuItem {
                label: s.dont_recommend.into(),
                action: PopupAction::DislikeTrack,
                is_header: false,
            },
            PopupMenuItem {
                label: s.menu_playback.into(),
                action: PopupAction::Header,
                is_header: true,
            },
            PopupMenuItem {
                label: s.play_next.into(),
                action: PopupAction::PlayNext,
                is_header: false,
            },
            PopupMenuItem {
                label: s.add_to_queue.into(),
                action: PopupAction::AddToQueue,
                is_header: false,
            },
            PopupMenuItem {
                label: s.mix_inspired.into(),
                action: PopupAction::MixFromTrack,
                is_header: false,
            },
            PopupMenuItem {
                label: s.menu_media.into(),
                action: PopupAction::Header,
                is_header: true,
            },
            PopupMenuItem {
                label: s.track_album.into(),
                action: PopupAction::ViewAlbum,
                is_header: false,
            },
            PopupMenuItem {
                label: s.track_artist.into(),
                action: PopupAction::ViewArtist,
                is_header: false,
            },
            PopupMenuItem {
                label: s.share.into(),
                action: PopupAction::Share,
                is_header: false,
            },
            PopupMenuItem {
                label: s.track_info.into(),
                action: PopupAction::TrackInfo,
                is_header: false,
            },
        ];
        Self {
            title: None,
            items,
            selected: 1, // First selectable item
            target: PopupTarget::Track(Box::new(track)),
            is_favorite,
            sub_menu: None,
            playlist_context: None,
        }
    }

    /// Like `full`, but for a track displayed inside a playlist detail view.
    /// "Add to playlist" is replaced by "Remove from this playlist".
    fn full_in_playlist(track: TrackData, is_favorite: bool, playlist_id: String) -> Self {
        let mut menu = Self::full(track, is_favorite);
        for item in menu.items.iter_mut() {
            if matches!(item.action, PopupAction::AddToPlaylist) {
                item.label = t().remove_from_playlist.into();
                item.action = PopupAction::RemoveFromPlaylist;
            }
        }
        menu.playlist_context = Some(playlist_id);
        menu
    }

    /// Build the manage-only menu (for `Ctrl+Space` on currently playing track).
    fn manage_only(track: TrackData, is_favorite: bool) -> Self {
        let s = t();
        let fav_label = if is_favorite {
            s.remove_from_favorites
        } else {
            s.add_to_favorites
        };
        let title = format!("{} — {}", track.title, track.artist);
        let items = vec![
            PopupMenuItem {
                label: s.menu_manage.into(),
                action: PopupAction::Header,
                is_header: true,
            },
            PopupMenuItem {
                label: fav_label.into(),
                action: PopupAction::ToggleFavorite,
                is_header: false,
            },
            PopupMenuItem {
                label: s.add_to_playlist.into(),
                action: PopupAction::AddToPlaylist,
                is_header: false,
            },
            PopupMenuItem {
                label: s.download_for_offline.into(),
                action: PopupAction::DownloadOffline,
                is_header: false,
            },
            PopupMenuItem {
                label: s.dont_recommend.into(),
                action: PopupAction::DislikeTrack,
                is_header: false,
            },
            PopupMenuItem {
                label: s.track_info.into(),
                action: PopupAction::TrackInfo,
                is_header: false,
            },
        ];
        Self {
            title: Some(title),
            items,
            selected: 1,
            target: PopupTarget::Track(Box::new(track)),
            is_favorite,
            sub_menu: None,
            playlist_context: None,
        }
    }

    /// Build a confirmation modal for removing a track from favorites.
    pub fn confirm_remove_favorite(track: TrackData) -> Self {
        Self {
            title: None,
            items: Vec::new(),
            selected: 0,
            target: PopupTarget::Track(Box::new(track)),
            is_favorite: true,
            sub_menu: Some(SubMenu::ConfirmRemoveFavorite { confirm_yes: false }),
            playlist_context: None,
        }
    }

    /// Build a context menu for an artist item.
    fn for_artist(artist_id: String, name: String, is_favorite: bool) -> Self {
        let s = t();
        let fav_label = if is_favorite {
            s.remove_from_favorites
        } else {
            s.add_to_favorites
        };
        let items = vec![
            PopupMenuItem {
                label: s.menu_manage.into(),
                action: PopupAction::Header,
                is_header: true,
            },
            PopupMenuItem {
                label: fav_label.into(),
                action: PopupAction::ToggleFavoriteArtist,
                is_header: false,
            },
            PopupMenuItem {
                label: s.track_artist.into(),
                action: PopupAction::ViewArtist,
                is_header: false,
            },
        ];
        Self {
            title: Some(format!(" {} ", name)),
            items,
            selected: 1,
            target: PopupTarget::Artist { artist_id, name },
            is_favorite,
            sub_menu: None,
            playlist_context: None,
        }
    }

    /// Build a context menu for an album item.
    fn for_album(album_id: String, title: String, artist: String, is_favorite: bool) -> Self {
        let s = t();
        let fav_label = if is_favorite {
            s.remove_from_favorites
        } else {
            s.add_to_favorites
        };
        let items = vec![
            PopupMenuItem {
                label: s.menu_manage.into(),
                action: PopupAction::Header,
                is_header: true,
            },
            PopupMenuItem {
                label: fav_label.into(),
                action: PopupAction::ToggleFavoriteAlbum,
                is_header: false,
            },
            PopupMenuItem {
                label: s.album_page.into(),
                action: PopupAction::ViewAlbum,
                is_header: false,
            },
        ];
        Self {
            title: Some(format!(" {} — {} ", title, artist)),
            items,
            selected: 1,
            target: PopupTarget::Album {
                album_id,
                title,
                artist,
            },
            is_favorite,
            sub_menu: None,
            playlist_context: None,
        }
    }

    /// Build a context menu for a playlist item.
    fn for_playlist(playlist_id: String, title: String, nb_songs: u64) -> Self {
        let s = t();
        let items = vec![
            PopupMenuItem {
                label: s.menu_manage.into(),
                action: PopupAction::Header,
                is_header: true,
            },
            PopupMenuItem {
                label: s.rename_playlist.into(),
                action: PopupAction::RenamePlaylist,
                is_header: false,
            },
            PopupMenuItem {
                label: s.delete_playlist.into(),
                action: PopupAction::DeletePlaylist,
                is_header: false,
            },
            PopupMenuItem {
                label: s.download_for_offline.into(),
                action: PopupAction::DownloadContainerOffline,
                is_header: false,
            },
        ];
        Self {
            title: Some(format!(" {} ", title)),
            items,
            selected: 1,
            target: PopupTarget::Playlist {
                playlist_id,
                title,
                nb_songs,
            },
            is_favorite: false,
            sub_menu: None,
            playlist_context: None,
        }
    }

    /// Menu shown in offline mode: the only thing that can be done to a
    /// downloaded track, album or playlist is dropping it from storage.
    fn remove_offline_only(target: PopupTarget) -> Self {
        let s = t();
        let title = match &target {
            PopupTarget::Track(track) => format!(" {} — {} ", track.title, track.artist),
            PopupTarget::Album { title, artist, .. } => format!(" {title} — {artist} "),
            PopupTarget::Playlist { title, .. } => format!(" {title} "),
            PopupTarget::Artist { name, .. } => format!(" {name} "),
        };
        let items = vec![
            PopupMenuItem {
                label: s.menu_manage.into(),
                action: PopupAction::Header,
                is_header: true,
            },
            PopupMenuItem {
                label: s.remove_from_offline.into(),
                action: PopupAction::RemoveOffline,
                is_header: false,
            },
        ];
        Self {
            title: Some(title),
            items,
            selected: 1,
            target,
            is_favorite: false,
            sub_menu: None,
            playlist_context: None,
        }
    }

    /// Move selection to next selectable item.
    fn select_next(&mut self) {
        let len = self.items.len();
        let mut next = self.selected + 1;
        for _ in 0..len {
            if next >= len {
                next = 0;
            }
            if !self.items[next].is_header {
                self.selected = next;
                return;
            }
            next += 1;
        }
    }

    /// Move selection to previous selectable item.
    fn select_prev(&mut self) {
        let len = self.items.len();
        let mut prev = if self.selected == 0 {
            len - 1
        } else {
            self.selected - 1
        };
        for _ in 0..len {
            if !self.items[prev].is_header {
                self.selected = prev;
                return;
            }
            prev = if prev == 0 { len - 1 } else { prev - 1 };
        }
    }
}

/// Overlay menus independent from track popups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    /// Keyboard shortcuts help screen.
    Help { scroll: usize },
    /// Settings menu with selectable entries.
    Settings { selected: usize },
    /// Theme picker.
    ThemePicker { selected: usize },
    /// Audio quality picker.
    QualityPicker { selected: usize },
    /// Language picker.
    LanguagePicker { selected: usize },
    /// Graphic equalizer; `column` is the focused column: 0 is the global
    /// gain, band `i` is column `i + 1`.
    Equalizer { column: usize },
    /// Album detail view. `from_artist` is true when opened from the artist detail page.
    AlbumDetail { from_artist: bool },
    /// Artist detail view.
    ArtistDetail,
    /// Playlist detail modal.
    PlaylistDetail { selected: usize },
    /// Podcast show episodes modal. Reads the same `playlist_detail` state as
    /// `PlaylistDetail`, minus the playlist-only actions.
    ShowDetail { selected: usize },
    /// Genre/category detail page.
    GenreDetail {
        sub_tab: GenreDetailSubTab,
        selected: usize,
    },
    /// Waiting list (upcoming tracks in queue).
    WaitingList { selected: usize },
    /// Track list of a downloaded album or playlist (Offline tab), as a modal.
    OfflineDetail {
        /// True when the target is a playlist, false for an album.
        playlist: bool,
        /// Index into `offline_playlists` / `offline_albums`.
        index: usize,
        /// Cursor within the modal's (filtered) track list.
        selected: usize,
    },
    /// Application info modal; `scroll` is the first visible line of its
    /// release notes, when it shows some.
    Info { scroll: usize },
    /// Update available dialog with 3 options.
    UpdateAvailable {
        version: String,
        download_url: String,
        selected: usize,
    },
    /// Update in progress (downloading/installing).
    Updating {
        version: String,
        progress_msg: String,
    },
    /// Global quick-jump fuzzy palette (`Ctrl+P`).
    CommandPalette { query: String, selected: usize },
}

impl NavOverlay {
    /// Convert a daemon-side NavOverlay into a client-side Overlay.
    fn to_overlay(self) -> Overlay {
        match self {
            NavOverlay::ArtistDetail => Overlay::ArtistDetail,
            NavOverlay::AlbumDetail { from_artist } => Overlay::AlbumDetail { from_artist },
            NavOverlay::PlaylistDetail => Overlay::PlaylistDetail { selected: 0 },
            NavOverlay::GenreDetail => Overlay::GenreDetail {
                sub_tab: GenreDetailSubTab::default(),
                selected: 0,
            },
        }
    }
}

impl Overlay {
    /// Convert a client-side Overlay to a daemon-side NavOverlay (if applicable).
    fn to_nav(&self) -> Option<NavOverlay> {
        match self {
            Overlay::ArtistDetail => Some(NavOverlay::ArtistDetail),
            Overlay::AlbumDetail { from_artist } => Some(NavOverlay::AlbumDetail {
                from_artist: *from_artist,
            }),
            Overlay::PlaylistDetail { .. } => Some(NavOverlay::PlaylistDetail),
            Overlay::GenreDetail { .. } => Some(NavOverlay::GenreDetail),
            _ => None,
        }
    }
}

/// A clickable widget recorded by the draw pass.
#[derive(Debug, Clone, Copy)]
pub enum ClickTarget {
    /// Tab in the top tab bar.
    Tab(ActiveTab),
    /// Category chip of the active tab, by index in the category's `ALL` list.
    Category(usize),
    /// Sub-tab of the artist detail page, by index in `ArtistSubTab::ALL`.
    ArtistSubTab(usize),
    /// Sub-tab of the genre detail page, by index in `GenreDetailSubTab::ALL`.
    GenreSubTab(usize),
    /// Search / filter text input of the active tab.
    FilterInput,
    /// "f Flow" chip in the player bar.
    FlowChip,
    /// "m Mix" chip in the player bar: mix inspired by the playing track.
    MixChip,
    /// Heart icon / Like button in the player bar to toggle favorite for current track.
    ToggleLikeCurrentTrack,
    /// Playing track's name / progress bar in the player bar.
    CurrentTrack,
    /// "g Shuffle" button on the Favorites tab.
    ShuffleFavorites,
    /// "Esc Back to …" hint at the top of a detail page.
    Back,
    /// Cover + metadata column of the album / artist detail pages.
    DetailLeftPanel,
    /// Filter input of the "Add to playlist" picker.
    PlaylistFilterInput,
    /// Transparency switch of the theme picker.
    TransparencyToggle,
    /// Yes / no button of the delete-playlist confirmation.
    ConfirmChoice(bool),
    /// Entry inside the Modern layout vertical sidebar.
    SidebarItem(SidebarItem),
    /// Header / breadcrumb button that toggles the Modern layout sidebar.
    ToggleSidebar,
    /// Track row inside the docked Modern queue side panel.
    QueueRow(usize),
    /// Close/toggle button in the docked queue side panel header.
    ToggleQueuePanel,
}

/// Which list the rows recorded by the draw pass belong to — a click selects
/// the row in that list's own cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowsKind {
    /// Main list of the active tab (and its category).
    Tab,
    AlbumDetail,
    ArtistDetail,
    GenreDetail,
    PlaylistDetail,
    WaitingList,
    /// Track list of the offline album/playlist detail modal.
    OfflineDetail,
    /// Option list of the open modal (menus, pickers, settings).
    Modal,
}

/// The visible rows of the topmost list, as laid out by the last draw pass.
#[derive(Debug, Clone, Copy)]
pub struct RowsArea {
    /// Data rows only — title, header and footer lines excluded.
    area: Rect,
    /// Index of the list's first visible row.
    offset: usize,
    /// Item count, so clicks past the last row are ignored.
    len: usize,
    kind: RowsKind,
}

impl RowsArea {
    /// Index of the list item drawn at this cell, if any.
    fn index_at(&self, col: u16, row: u16) -> Option<usize> {
        if !contains(self.area, col, row) {
            return None;
        }
        let index = self.offset + (row - self.area.y) as usize;
        (index < self.len).then_some(index)
    }
}

/// Screen regions recorded by the draw pass so mouse clicks can be routed to
/// the widget under the cursor. Rebuilt from scratch on every frame.
#[derive(Debug, Default)]
pub struct ClickAreas {
    targets: Vec<(Rect, ClickTarget)>,
    rows: Option<RowsArea>,
    /// Outline of the topmost modal, if one is open: clicking outside it closes
    /// the modal, and nothing drawn behind it is clickable.
    modal: Option<Rect>,
}

impl ClickAreas {
    /// Topmost target under this cell — later draws win, as they render on top.
    fn hit(&self, col: u16, row: u16) -> Option<ClickTarget> {
        self.targets
            .iter()
            .rev()
            .find(|(rect, _)| contains(*rect, col, row))
            .map(|(_, target)| *target)
    }
}

fn contains(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x && col < rect.right() && row >= rect.y && row < rect.bottom()
}

impl PlaylistSort {
    pub fn next(self) -> Self {
        match self {
            Self::Default => Self::RecentlyAdded,
            Self::RecentlyAdded => Self::Title,
            Self::Title => Self::Artist,
            Self::Artist => Self::Album,
            Self::Album => Self::Duration,
            Self::Duration => Self::Default,
        }
    }

    pub fn label(self) -> &'static str {
        let s = t();
        match self {
            Self::Default => s.sort_default,
            Self::RecentlyAdded => s.sort_recently_added,
            Self::Title => s.sort_title,
            Self::Artist => s.sort_artist,
            Self::Album => s.sort_album,
            Self::Duration => s.sort_duration,
        }
    }

    /// Track indices of `tracks` in this display order. Ties keep the
    /// playlist's order (stable sort), so an artist's tracks stay grouped by
    /// album and an album's tracks stay in playlist order.
    pub fn order(self, tracks: &[TrackData]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..tracks.len()).collect();
        let key = |i: usize, f: fn(&TrackData) -> &str| f(&tracks[i]).to_lowercase();
        match self {
            Self::Default => {}
            // Without any DATE_ADD (not every endpoint sends it), fall back to
            // the reverse playlist order, which is the order tracks were added
            // in for a playlist that was never reordered by hand.
            Self::RecentlyAdded if tracks.iter().all(|t| t.date_add == 0) => order.reverse(),
            Self::RecentlyAdded => order.sort_by_key(|&i| std::cmp::Reverse(tracks[i].date_add)),
            Self::Title => {
                order.sort_by_cached_key(|&i| (key(i, |t| &t.title), key(i, |t| &t.artist)))
            }
            Self::Artist => {
                order.sort_by_cached_key(|&i| (key(i, |t| &t.artist), key(i, |t| &t.album)))
            }
            Self::Album => {
                order.sort_by_cached_key(|&i| (key(i, |t| &t.album), key(i, |t| &t.artist)))
            }
            Self::Duration => order.sort_by_key(|&i| tracks[i].duration_secs()),
        }
        order
    }
}

/// View state used by UI rendering functions.
/// Combines daemon snapshot with local client-only state.
pub struct ViewState {
    // From daemon snapshot
    pub screen: Screen,
    pub active_tab: ActiveTab,
    pub status: PlaybackStatus,
    pub current_track: Option<TrackData>,
    pub quality: AudioQuality,
    pub position_secs: u64,
    pub duration_secs: u64,
    pub volume: f32,
    pub equalizer: EqSettings,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub queue: Vec<TrackData>,
    pub queue_index: usize,
    pub search_results: Vec<TrackData>,
    pub search_selected: usize,
    pub search_loading: bool,
    pub search_category: SearchCategory,
    pub search_display: Vec<DisplayItem>,
    pub favorites: Vec<TrackData>,
    pub favorites_selected: usize,
    pub favorites_loading: bool,
    pub favorites_category: FavoritesCategory,
    pub favorites_display: Vec<DisplayItem>,
    pub favorites_filter_input: String,
    pub favorites_filter_typing: bool,
    pub favorites_filtered: Vec<(usize, DisplayItem)>,
    pub favorites_filter_selected: usize,
    pub favorite_track_ids: Vec<String>,
    pub favorite_artist_ids: Vec<String>,
    pub favorite_album_ids: Vec<String>,
    pub vim_keys: bool,
    pub layout_mode: LayoutMode,
    /// User preference for festive December snowfall in the central background.
    pub christmas_snow: bool,
    /// User-defined external commands keyed by `"1"`..=`"9"` (`config.json`).
    pub custom_actions:
        std::collections::BTreeMap<String, deezer_core::config::CustomActionCommand>,
    /// Whether the current local month is December (turns off Jan 1st).
    pub snow_season: bool,
    /// User toggled the Modern sidebar hidden (`Ctrl+B`).
    pub sidebar_collapsed: bool,
    /// Floating sidebar drawer opened on top of content (`Tab` when narrow/collapsed).
    pub sidebar_drawer_open: bool,
    /// Whether keyboard focus is currently on the Modern vertical sidebar.
    pub sidebar_focused: bool,
    /// Updated each draw pass: true when the Modern sidebar is actually visible.
    pub sidebar_visible: bool,
    /// Cursor index inside `SidebarItem::all(is_offline)` while sidebar is focused.
    pub sidebar_selected: usize,
    /// User toggled the Modern docked queue side panel open (`w` on wide screens).
    pub queue_docked: bool,
    /// Updated each draw pass: true when the docked queue panel is actually visible.
    pub queue_visible: bool,
    /// Whether keyboard focus is currently on the docked queue side panel.
    pub queue_focused: bool,
    /// Selected row index inside the docked queue side panel.
    pub queue_selected: usize,
    /// Last rendered terminal width, used to decide docked vs modal queue.
    pub last_frame_width: u16,
    pub offline_category: OfflineCategory,
    pub offline_tracks: Vec<OfflineTrack>,
    pub offline_albums: Vec<AlbumDetail>,
    pub offline_playlists: Vec<PlaylistDetail>,
    pub offline_selected: usize,
    pub offline_loading: bool,
    pub offline_track_ids: Vec<String>,
    pub explore_category: ExploreCategory,
    pub new_releases: Vec<AlbumData>,
    pub new_releases_selected: usize,
    pub new_releases_loading: bool,
    pub new_releases_error: bool,
    pub radios: Vec<RadioItem>,
    pub radios_filtered: Vec<RadioItem>,
    pub radios_selected: usize,
    pub radios_loading: bool,
    pub radio_filter_input: String,
    pub radio_filter_typing: bool,
    pub moods: Vec<MoodEntry>,
    pub moods_selected: usize,
    pub moods_loading: bool,
    pub genres: Vec<GenreItem>,
    pub genres_filtered: Vec<GenreItem>,
    pub genres_selected: usize,
    pub genres_loading: bool,
    pub genres_filter_input: String,
    pub genres_filter_typing: bool,
    pub playlists: Vec<PlaylistData>,
    pub album_detail: Option<AlbumDetail>,
    pub album_detail_selected: usize,
    pub album_detail_loading: bool,
    pub album_detail_left_scroll: u16,
    pub album_detail_left_focused: bool,
    pub album_detail_left_scrollable: bool,
    pub artist_detail: Option<ArtistDetail>,
    pub artist_detail_selected: usize,
    pub artist_detail_loading: bool,
    pub artist_detail_sub_tab: ArtistSubTab,
    pub artist_detail_left_scroll: u16,
    pub artist_detail_left_focused: bool,
    pub artist_detail_left_scrollable: bool,
    pub playlist_detail: Option<PlaylistDetail>,
    pub playlist_detail_loading: bool,
    /// Fuzzy filter of the open playlist detail modal's track list (`/`).
    pub playlist_detail_filter_input: String,
    pub playlist_detail_filter_typing: bool,
    /// Display order of the playlist detail modal (`o`). Client-only.
    pub playlist_detail_sort: PlaylistSort,
    /// "What's new" shown in the info modal after an upgrade; empty otherwise.
    pub release_notes: Vec<NoteLine>,
    pub genre_detail: Option<GenreDetail>,
    pub genre_detail_loading: bool,
    pub status_msg: Option<String>,
    /// When `status_msg` last changed — the notification auto-hides after
    /// [`STATUS_MSG_TTL`], even though the daemon keeps the text in snapshots.
    pub status_msg_at: Option<Instant>,
    pub login_error: Option<String>,
    pub login_loading: bool,
    pub family_profiles: Vec<deezer_core::api::models::FamilyProfile>,
    pub family_profile_selected: usize,
    pub family_profile_retry: bool,
    pub family_switchable: bool,
    /// Profile in use before Settings → Change profile (see
    /// [`ViewState::family_profile_back`]).
    pub family_profile_previous: Option<u64>,
    pub user_name: Option<String>,
    pub is_offline: bool,

    // Local client state — Offline tab
    /// Fuzzy filter applied to the Offline tab (all three categories).
    pub offline_filter_input: String,
    pub offline_filter_typing: bool,
    /// Selection within the filtered list of the active offline category.
    pub offline_filter_selected: usize,
    /// Fuzzy filter of the offline album/playlist detail modal.
    pub offline_detail_filter_input: String,
    pub offline_detail_filter_typing: bool,

    pub input_mode: InputMode,
    pub search_input: String,
    pub login_mode: LoginMode,
    pub login_input: String,
    pub login_cursor: usize,
    pub popup: Option<PopupMenu>,
    pub overlay: Option<Overlay>,
    /// Navigation history stack for overlays (Esc pops back).
    pub overlay_stack: Vec<Overlay>,
    /// Pending navigation commands to send to daemon (queued by overlay changes).
    pub nav_commands: Vec<Command>,
    /// False until the daemon's first snapshot has been applied.
    pub synced_with_daemon: bool,
    pub toast: Option<Toast>,

    // Cover art image (client-side only)
    pub cover_image: Option<StatefulProtocol>,
    /// URL of the currently loaded cover image (to avoid re-fetching).
    pub cover_image_url: String,
    /// Screen rect where the real cover image was last drawn, so overlays can
    /// dim the background around it without touching the image cells (dimming
    /// sixel/kitty image cells corrupts the artwork). `None` when no image.
    pub cover_image_area: Option<Rect>,
    /// Cover art for the currently playing track (Modern sidebar card).
    pub now_playing_cover: Option<StatefulProtocol>,
    /// URL of the currently loaded playing-track cover image.
    pub now_playing_cover_url: String,
    /// Screen rect where the sidebar cover image was last drawn.
    pub now_playing_cover_area: Option<Rect>,

    /// Button area set by the UI draw pass, used for mouse hit-testing.
    pub login_button_area: Cell<Option<Rect>>,
    /// Rows of the Family profile picker drawn last frame, with the list's
    /// scroll offset, used for mouse hit-testing.
    pub login_profile_rows: Cell<Option<(Rect, usize)>>,
    /// Clickable regions of the last drawn frame.
    pub click: RefCell<ClickAreas>,
    /// Scroll offset each list was drawn with last frame, so the next draw can
    /// resume from it instead of recomputing the viewport from the top.
    pub scroll: RefCell<HashMap<RowsKind, usize>>,
}

/// How long a status notification stays visible before hiding itself.
pub const STATUS_MSG_TTL: Duration = Duration::from_secs(7);

/// How long the "Profile loaded" toast stays after a Family profile login.
const PROFILE_LOADED_TOAST: Duration = Duration::from_secs(4);

/// A temporary notification message that auto-dismisses.
#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub created_at: Instant,
    pub duration: Duration,
    pub is_error: bool,
}

impl Toast {
    pub fn new(message: String, duration: Duration) -> Self {
        Self {
            message,
            created_at: Instant::now(),
            duration,
            is_error: false,
        }
    }

    pub fn error(message: String, duration: Duration) -> Self {
        Self {
            message,
            created_at: Instant::now(),
            duration,
            is_error: true,
        }
    }

    pub fn is_expired(&self) -> bool {
        self.created_at.elapsed() >= self.duration
    }
}

/// Fuzzy match: returns true if every character of `query` appears in `target`
/// as a subsequence (in order, not necessarily contiguous). Both inputs should
/// already be lowercased by the caller.
pub(crate) fn fuzzy_match(query: &str, target: &str) -> bool {
    let mut target_chars = target.chars();
    'outer: for qc in query.chars() {
        loop {
            match target_chars.next() {
                Some(tc) if tc == qc => continue 'outer,
                Some(_) => continue,
                None => return false,
            }
        }
    }
    true
}

impl ViewState {
    fn from_snapshot(snap: &DaemonSnapshot) -> Self {
        let cfg = Config::load();
        let mut view = Self {
            screen: snap.screen,
            active_tab: snap.active_tab,
            status: snap.status,
            current_track: snap.current_track.clone(),
            quality: snap.quality,
            position_secs: snap.position_secs,
            duration_secs: snap.duration_secs,
            volume: snap.volume,
            equalizer: snap.equalizer.clone(),
            shuffle: snap.shuffle,
            repeat: snap.repeat,
            queue: snap.queue.clone(),
            queue_index: snap.queue_index,
            search_results: snap.search_results.clone(),
            search_selected: snap.search_selected,
            search_loading: snap.search_loading,
            search_category: snap.search_category,
            search_display: snap.search_display.clone(),
            favorites: snap.favorites.clone(),
            favorites_selected: snap.favorites_selected,
            favorites_loading: snap.favorites_loading,
            favorites_category: snap.favorites_category,
            favorites_display: snap.favorites_display.clone(),
            favorites_filter_input: String::new(),
            favorites_filter_typing: false,
            favorites_filtered: snap
                .favorites_display
                .iter()
                .enumerate()
                .map(|(i, item)| (i, item.clone()))
                .collect(),
            favorites_filter_selected: 0,
            favorite_track_ids: snap.favorite_track_ids.clone(),
            favorite_artist_ids: snap.favorite_artist_ids.clone(),
            favorite_album_ids: snap.favorite_album_ids.clone(),
            offline_category: snap.offline_category,
            offline_tracks: snap.offline_tracks.clone(),
            offline_albums: snap.offline_albums.clone(),
            offline_playlists: snap.offline_playlists.clone(),
            offline_selected: snap.offline_selected,
            offline_loading: snap.offline_loading,
            offline_track_ids: snap.offline_track_ids.clone(),
            explore_category: snap.explore_category,
            new_releases: snap.new_releases.clone(),
            new_releases_selected: snap.new_releases_selected,
            new_releases_loading: snap.new_releases_loading,
            new_releases_error: snap.new_releases_error,
            radios: snap.radios.clone(),
            radios_filtered: snap.radios.clone(),
            radios_selected: snap.radios_selected,
            radios_loading: snap.radios_loading,
            radio_filter_input: String::new(),
            radio_filter_typing: false,
            moods: snap.moods.clone(),
            moods_selected: snap.moods_selected,
            moods_loading: snap.moods_loading,
            genres: snap.genres.clone(),
            genres_filtered: snap.genres.clone(),
            genres_selected: snap.genres_selected,
            genres_loading: snap.genres_loading,
            genres_filter_input: String::new(),
            genres_filter_typing: false,
            playlists: snap.playlists.clone(),
            album_detail: snap.album_detail.clone(),
            album_detail_selected: snap.album_detail_selected,
            album_detail_loading: snap.album_detail_loading,
            album_detail_left_scroll: 0,
            album_detail_left_focused: false,
            album_detail_left_scrollable: false,
            artist_detail: snap.artist_detail.clone(),
            artist_detail_selected: snap.artist_detail_selected,
            artist_detail_loading: snap.artist_detail_loading,
            artist_detail_sub_tab: snap.artist_detail_sub_tab,
            artist_detail_left_scroll: 0,
            artist_detail_left_focused: false,
            artist_detail_left_scrollable: false,
            playlist_detail: snap.playlist_detail.clone(),
            playlist_detail_loading: snap.playlist_detail_loading,
            playlist_detail_filter_input: String::new(),
            playlist_detail_filter_typing: false,
            playlist_detail_sort: PlaylistSort::Default,
            release_notes: Vec::new(),
            genre_detail: snap.genre_detail.clone(),
            genre_detail_loading: snap.genre_detail_loading,
            status_msg: snap.status_msg.clone(),
            status_msg_at: snap.status_msg.as_ref().map(|_| Instant::now()),
            login_error: snap.login_error.clone(),
            login_loading: snap.login_loading,
            family_profiles: snap.family_profiles.clone(),
            family_profile_selected: family_profile_index(
                &snap.family_profiles,
                snap.family_profile_previous,
            ),
            family_profile_retry: snap.family_profile_retry,
            family_switchable: snap.family_switchable,
            family_profile_previous: snap.family_profile_previous,
            user_name: snap.user_name.clone(),
            is_offline: snap.is_offline,
            vim_keys: cfg.vim_keys,
            layout_mode: LayoutMode::from_config(cfg.layout.as_deref()),
            christmas_snow: cfg.christmas_snow,
            custom_actions: crate::custom_actions::filter_valid_actions(cfg.custom_actions),
            snow_season: crate::ui::snow::is_december(),
            sidebar_collapsed: false,
            sidebar_drawer_open: false,
            sidebar_focused: false,
            sidebar_visible: false,
            sidebar_selected: 0,
            queue_docked: false,
            queue_visible: false,
            queue_focused: false,
            queue_selected: 0,
            last_frame_width: 0,

            offline_filter_input: String::new(),
            offline_filter_typing: false,
            offline_filter_selected: 0,
            offline_detail_filter_input: String::new(),
            offline_detail_filter_typing: false,

            input_mode: InputMode::Normal,
            search_input: String::new(),
            login_mode: LoginMode::Button,
            login_input: String::new(),
            login_cursor: 0,
            popup: None,
            overlay: snap.nav_overlay.clone().map(|n| n.to_overlay()),
            overlay_stack: snap
                .nav_overlay_stack
                .iter()
                .cloned()
                .map(|n| n.to_overlay())
                .collect(),
            nav_commands: Vec::new(),
            synced_with_daemon: true,
            toast: None,
            cover_image: None,
            cover_image_url: String::new(),
            cover_image_area: None,
            now_playing_cover: None,
            now_playing_cover_url: String::new(),
            now_playing_cover_area: None,
            login_button_area: Cell::new(None),
            login_profile_rows: Cell::new(None),
            click: RefCell::default(),
            scroll: RefCell::default(),
        };
        view.restore_memory(&snap.view_memory);
        view
    }

    /// Placeholder shown until the daemon's first snapshot arrives.
    fn awaiting_daemon() -> Self {
        let mut view = Self::from_snapshot(&DaemonSnapshot::default());
        view.synced_with_daemon = false;
        view
    }

    /// The client-only part of the current page, for the daemon to keep.
    fn memory(&self) -> ViewMemory {
        let pages = self
            .overlay_stack
            .iter()
            .chain(self.overlay.as_ref())
            .filter_map(|o| match *o {
                Overlay::GenreDetail { sub_tab, selected } => {
                    Some(PageMemory { sub_tab, selected })
                }
                Overlay::PlaylistDetail { selected } => Some(PageMemory {
                    selected,
                    ..PageMemory::default()
                }),
                _ => None,
            })
            .collect();
        ViewMemory {
            search_input: self.search_input.clone(),
            favorites_filter: self.favorites_filter_input.clone(),
            favorites_selected: self.favorites_filter_selected,
            moods_selected: self.moods_selected,
            radio_filter: self.radio_filter_input.clone(),
            radios_selected: self.radios_selected,
            genres_filter: self.genres_filter_input.clone(),
            genres_selected: self.genres_selected,
            offline_filter: self.offline_filter_input.clone(),
            offline_selected: self.offline_filter_selected,
            album_selected: self.album_detail_selected,
            artist_selected: self.artist_detail_selected,
            artist_sub_tab: self.artist_detail_sub_tab,
            playlist_filter: self.playlist_detail_filter_input.clone(),
            playlist_sort: self.playlist_detail_sort,
            pages,
        }
    }

    fn restore_memory(&mut self, memory: &ViewMemory) {
        self.search_input = memory.search_input.clone();
        self.favorites_filter_input = memory.favorites_filter.clone();
        self.favorites_filter_selected = memory.favorites_selected;
        self.apply_favorites_filter();
        self.moods_selected = memory
            .moods_selected
            .min(self.moods.len().saturating_sub(1));
        self.radio_filter_input = memory.radio_filter.clone();
        self.apply_radio_filter();
        self.radios_selected = memory
            .radios_selected
            .min(self.radios_filtered.len().saturating_sub(1));
        self.genres_filter_input = memory.genres_filter.clone();
        self.apply_genres_filter();
        self.genres_selected = memory
            .genres_selected
            .min(self.genres_filtered.len().saturating_sub(1));
        self.offline_filter_input = memory.offline_filter.clone();
        self.offline_filter_selected = memory.offline_selected;
        self.clamp_offline_selection();
        self.album_detail_selected = self
            .album_detail
            .as_ref()
            .map_or(memory.album_selected, |d| {
                memory.album_selected.min(d.tracks.len().saturating_sub(1))
            });
        self.artist_detail_sub_tab = memory.artist_sub_tab;
        self.artist_detail_selected =
            self.artist_detail
                .as_ref()
                .map_or(memory.artist_selected, |d| {
                    let len = match self.artist_detail_sub_tab {
                        ArtistSubTab::TopTracks => d.top_tracks.len(),
                        ArtistSubTab::Albums | ArtistSubTab::Lives | ArtistSubTab::Other => {
                            d.albums_for_tab(self.artist_detail_sub_tab).len()
                        }
                        ArtistSubTab::Similar => d.similar_artists.len(),
                    };
                    memory.artist_selected.min(len.saturating_sub(1))
                });
        self.playlist_detail_filter_input = memory.playlist_filter.clone();
        self.playlist_detail_sort = memory.playlist_sort;
        let mut pages = memory.pages.iter();
        for overlay in self.overlay_stack.iter_mut().chain(self.overlay.as_mut()) {
            match overlay {
                Overlay::GenreDetail { sub_tab, selected } => {
                    if let Some(page) = pages.next() {
                        (*sub_tab, *selected) = (page.sub_tab, page.selected);
                    }
                }
                Overlay::PlaylistDetail { selected } => {
                    if let Some(page) = pages.next() {
                        *selected = page.selected;
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether festive snowfall should be rendered this frame (December only
    /// and not disabled by the user in Settings).
    pub fn is_snow_active(&self) -> bool {
        self.snow_season && self.christmas_snow
    }

    /// Ordered main entries of the Settings overlay. The Christmas snow toggle
    /// is shown only during December (`snow_season`).
    pub fn settings_entries(&self) -> Vec<SettingsEntry> {
        Self::settings_entries_for(self.snow_season)
    }

    fn settings_entries_for(snow_season: bool) -> Vec<SettingsEntry> {
        let mut entries = vec![
            SettingsEntry::Shortcuts,
            SettingsEntry::Themes,
            SettingsEntry::Quality,
            SettingsEntry::Equalizer,
            SettingsEntry::Language,
            SettingsEntry::VimKeys,
            SettingsEntry::Layout,
        ];
        if snow_season {
            entries.push(SettingsEntry::ChristmasSnow);
        }
        entries.extend([
            SettingsEntry::Logout,
            SettingsEntry::Background,
            SettingsEntry::Quit,
        ]);
        entries
    }

    /// Row index of the Quit entry in Settings.
    pub fn settings_quit_row(&self) -> usize {
        self.settings_entries().len() - 1
    }

    /// Row index of the Family "Change profile" entry in Settings (after a
    /// blank line and dim section header).
    pub fn settings_change_profile_row(&self) -> usize {
        self.settings_quit_row() + 3
    }

    /// Focus the search input automatically when landing on an empty Search page.
    fn maybe_autofocus_search(&mut self) {
        if self.active_tab == ActiveTab::Search
            && self.search_display.is_empty()
            && !self.search_loading
            && !self.sidebar_focused
            && !self.queue_focused
            && self.overlay.is_none()
            && self.popup.is_none()
        {
            self.input_mode = InputMode::Typing;
        }
    }

    /// True when the Modern sidebar is docked alongside content (wide screen,
    /// not collapsed, not in floating drawer mode). When false on a narrow or
    /// collapsed window, pages render their own horizontal sub-section bar.
    pub fn has_docked_sidebar(&self) -> bool {
        self.layout_mode.is_modern() && self.sidebar_visible && !self.sidebar_drawer_open
    }

    /// Sync `sidebar_selected` to the currently active `(active_tab, category)`.
    pub fn sync_sidebar_selection(&mut self) {
        let active = SidebarItem::active(self);
        let items = SidebarItem::all(self.is_offline);
        if let Some(pos) = items.iter().position(|&item| item == active) {
            self.sidebar_selected = pos;
        } else {
            self.sidebar_selected = 0;
        }
    }

    /// Whether a key represents navigating up (Up arrow, or 'k' if vim_keys is enabled).
    pub fn is_nav_up(&self, code: KeyCode) -> bool {
        Self::nav_up(code, self.vim_keys)
    }

    pub fn nav_up(code: KeyCode, vim_keys: bool) -> bool {
        code == KeyCode::Up || (vim_keys && code == KeyCode::Char('k'))
    }

    /// Whether a key represents navigating down (Down arrow, or 'j' if vim_keys is enabled).
    pub fn is_nav_down(&self, code: KeyCode) -> bool {
        Self::nav_down(code, self.vim_keys)
    }

    pub fn nav_down(code: KeyCode, vim_keys: bool) -> bool {
        code == KeyCode::Down || (vim_keys && code == KeyCode::Char('j'))
    }

    /// Whether a key represents navigating left (Left arrow, or 'h' if vim_keys is enabled).
    pub fn is_nav_left(&self, code: KeyCode) -> bool {
        Self::nav_left(code, self.vim_keys)
    }

    pub fn nav_left(code: KeyCode, vim_keys: bool) -> bool {
        code == KeyCode::Left || (vim_keys && code == KeyCode::Char('h'))
    }

    /// Whether a key represents navigating right (Right arrow, or 'l' if vim_keys is enabled).
    pub fn is_nav_right(&self, code: KeyCode) -> bool {
        Self::nav_right(code, self.vim_keys)
    }

    pub fn nav_right(code: KeyCode, vim_keys: bool) -> bool {
        code == KeyCode::Right || (vim_keys && code == KeyCode::Char('l'))
    }

    /// The profile `Esc` in the Family picker goes back to: the one in use
    /// before Settings → Change profile, if the picker still lists it. `None`
    /// means `Esc` logs out.
    pub fn family_profile_back(&self) -> Option<u64> {
        self.family_profile_previous
            .filter(|id| self.family_profiles.iter().any(|p| p.user_id == *id))
    }

    /// Set the transient status notification and restart its display timer.
    pub fn set_status_msg(&mut self, msg: Option<String>) {
        self.status_msg_at = msg.as_ref().map(|_| Instant::now());
        self.status_msg = msg;
    }

    /// The status notification, or `None` once it has been on screen for
    /// [`STATUS_MSG_TTL`].
    pub fn visible_status_msg(&self) -> Option<&str> {
        match self.status_msg_at {
            Some(at) if at.elapsed() < STATUS_MSG_TTL => self.status_msg.as_deref(),
            _ => None,
        }
    }

    /// Push current overlay onto the stack and navigate to a new one.
    /// Also queues the corresponding daemon nav command if it's a nav overlay.
    fn push_overlay(&mut self, new: Overlay) {
        if let Some(nav) = new.to_nav() {
            self.nav_commands.push(Command::PushNavOverlay(nav));
        }
        if let Some(current) = self.overlay.take() {
            self.overlay_stack.push(current);
        }
        self.overlay = Some(new);
    }

    /// Pop back to the previous overlay (or None if stack is empty).
    /// Only sends daemon nav command if the current overlay is a nav type.
    fn pop_overlay(&mut self) {
        if self.overlay.as_ref().and_then(|o| o.to_nav()).is_some() {
            self.nav_commands.push(Command::PopNavOverlay);
        }
        self.overlay = self.overlay_stack.pop();
    }

    /// Set a nav overlay as the top-level (clear stack first).
    /// Used when entering a detail view from the main content area.
    fn set_nav_overlay(&mut self, new: Overlay) {
        self.overlay_stack.clear();
        self.overlay = Some(new.clone());
        if let Some(nav) = new.to_nav() {
            self.nav_commands.push(Command::ClearNavOverlayStack);
            self.nav_commands.push(Command::PushNavOverlay(nav));
        }
    }

    /// Dismiss every open overlay and clear the daemon's nav stack.
    fn clear_overlays(&mut self) {
        self.overlay = None;
        self.overlay_stack.clear();
        self.nav_commands.push(Command::ClearNavOverlayStack);
    }

    /// Update from a new daemon snapshot, preserving local-only state.
    /// True while a returning modal (help, settings, pickers, dialogs) is open.
    /// Detail pages and the waiting list are not modals — they render as page
    /// content and register their own clickable rows.
    pub fn has_modal_overlay(&self) -> bool {
        matches!(
            self.overlay,
            Some(
                Overlay::Help { .. }
                    | Overlay::Settings { .. }
                    | Overlay::ThemePicker { .. }
                    | Overlay::QualityPicker { .. }
                    | Overlay::LanguagePicker { .. }
                    | Overlay::Equalizer { .. }
                    | Overlay::Info { .. }
                    | Overlay::UpdateAvailable { .. }
                    | Overlay::Updating { .. }
                    | Overlay::CommandPalette { .. }
            )
        )
    }

    /// Drop the previous frame's clickable regions. Called once per draw pass,
    /// and again by each modal so the page behind it stops being clickable.
    pub fn clear_click_areas(&self) {
        let mut click = self.click.borrow_mut();
        click.targets.clear();
        click.rows = None;
        click.modal = None;
    }

    /// Record the outline of a modal being drawn: clicks outside it close it.
    /// Also clears what was recorded behind, which the modal covers.
    pub fn record_modal(&self, area: Rect) {
        self.clear_click_areas();
        self.click.borrow_mut().modal = Some(area);
    }

    /// Record a clickable widget drawn at `rect`.
    pub fn record_click(&self, rect: Rect, target: ClickTarget) {
        self.click.borrow_mut().targets.push((rect, target));
    }

    /// Record the list drawn in `area` as clickable. `top` is how many lines the
    /// table spends on its title and header before the first data row; `offset`
    /// is the scroll offset ratatui laid the table out with this frame.
    pub fn record_rows(&self, area: Rect, top: u16, offset: usize, len: usize, kind: RowsKind) {
        let rows = Rect {
            y: area.y + top,
            height: area.height.saturating_sub(top),
            ..area
        };
        self.click.borrow_mut().rows = Some(RowsArea {
            area: rows,
            offset,
            len,
            kind,
        });
        // Carry the offset into the next frame so `table_state` can resume from it.
        self.scroll.borrow_mut().insert(kind, offset);
    }

    /// `TableState` for `kind`, seeded with the offset the same list was drawn
    /// with last frame.
    ///
    /// Building a `TableState::default()` per frame instead pins the offset at
    /// 0, and ratatui then scrolls the minimum needed to reveal the cursor —
    /// which parks the cursor on the last visible row and scrolls the viewport
    /// under it on every move. Resuming from the previous offset keeps the
    /// cursor moving inside the viewport and only scrolls at the edges.
    ///
    /// A stale offset (list swapped, items removed) is self-correcting:
    /// ratatui clamps it to keep `selected` visible.
    pub fn table_state(&self, kind: RowsKind, selected: usize) -> TableState {
        let offset = self.scroll.borrow().get(&kind).copied().unwrap_or(0);
        TableState::default()
            .with_selected(Some(selected))
            .with_offset(offset)
    }

    /// Focus the active tab's search or filter input — the `/` and `Ctrl+F`
    /// shortcuts, and clicking the input bar.
    /// Focus the active page's search or filter input without erasing existing text.
    pub fn focus_filter_input(&mut self) {
        // An open playlist detail modal captures the filter shortcut for its
        // own track search instead of the tab underneath.
        if let Some(Overlay::PlaylistDetail { selected }) = self.overlay.as_mut() {
            *selected = 0;
            self.playlist_detail_filter_typing = true;
            return;
        }
        match self.active_tab {
            ActiveTab::Search => {
                self.input_mode = InputMode::Typing;
            }
            ActiveTab::Favorites => {
                self.favorites_filter_typing = true;
                self.apply_favorites_filter();
            }
            ActiveTab::Explore => match self.explore_category {
                ExploreCategory::Moods | ExploreCategory::Discovery => {}
                ExploreCategory::Categories => {
                    self.genres_filter_typing = true;
                    self.apply_genres_filter();
                }
                ExploreCategory::Radios => {
                    self.radio_filter_typing = true;
                    self.apply_radio_filter();
                }
            },
            ActiveTab::Downloads => {
                self.offline_filter_typing = true;
            }
        }
    }

    /// Clear the playlist detail modal's track filter and sort (on open /
    /// re-open).
    pub fn reset_playlist_detail_filter(&mut self) {
        self.playlist_detail_filter_input.clear();
        self.playlist_detail_filter_typing = false;
        self.playlist_detail_sort = PlaylistSort::Default;
    }

    /// Leave every text input: the mouse moved the focus somewhere else.
    pub fn blur_inputs(&mut self) {
        self.input_mode = InputMode::Normal;
        self.favorites_filter_typing = false;
        self.radio_filter_typing = false;
        self.genres_filter_typing = false;
        self.offline_filter_typing = false;
        self.playlist_detail_filter_typing = false;
        if let Some(SubMenu::PlaylistPicker { filter_typing, .. }) = self
            .popup
            .as_mut()
            .and_then(|popup| popup.sub_menu.as_mut())
        {
            *filter_typing = false;
        }
    }

    fn update_from_snapshot(&mut self, snap: DaemonSnapshot) {
        // The first snapshot restores the page the previous window was on.
        // Afterwards the client is authoritative for navigation, or snapshots
        // would race with pushes the daemon has not acknowledged yet.
        if !self.synced_with_daemon {
            *self = Self::from_snapshot(&snap);
            return;
        }

        let prev_screen = self.screen;
        let prev_tab = self.active_tab;
        let was_logging_in = self.login_loading;

        self.screen = snap.screen;
        self.active_tab = snap.active_tab;
        self.status = snap.status;
        self.current_track = snap.current_track;
        self.quality = snap.quality;
        self.position_secs = snap.position_secs;
        self.duration_secs = snap.duration_secs;
        self.volume = snap.volume;
        self.equalizer = snap.equalizer;
        self.shuffle = snap.shuffle;
        self.repeat = snap.repeat;
        self.queue = snap.queue;
        self.queue_index = snap.queue_index;
        self.search_results = snap.search_results;
        self.search_selected = snap.search_selected;
        self.search_loading = snap.search_loading;
        self.search_category = snap.search_category;
        self.search_display = snap.search_display;
        if prev_tab != ActiveTab::Search && self.active_tab == ActiveTab::Search {
            self.maybe_autofocus_search();
        } else if prev_tab == ActiveTab::Search && self.active_tab != ActiveTab::Search {
            self.input_mode = InputMode::Normal;
        }
        self.favorites = snap.favorites;
        self.favorites_selected = snap.favorites_selected;
        self.favorites_loading = snap.favorites_loading;
        // Reset filter when category changes
        if self.favorites_category != snap.favorites_category {
            self.favorites_filter_input.clear();
            self.favorites_filter_typing = false;
        }
        self.favorites_category = snap.favorites_category;
        self.favorites_display = snap.favorites_display;
        self.apply_favorites_filter();
        self.favorite_track_ids = snap.favorite_track_ids;
        self.favorite_artist_ids = snap.favorite_artist_ids;
        self.favorite_album_ids = snap.favorite_album_ids;
        self.offline_category = snap.offline_category;
        self.offline_tracks = snap.offline_tracks;
        self.offline_albums = snap.offline_albums;
        self.offline_playlists = snap.offline_playlists;
        self.clamp_offline_selection();
        self.offline_selected = snap.offline_selected;
        self.offline_loading = snap.offline_loading;
        self.offline_track_ids = snap.offline_track_ids;
        self.explore_category = snap.explore_category;
        self.new_releases = snap.new_releases;
        self.new_releases_selected = snap.new_releases_selected;
        self.new_releases_loading = snap.new_releases_loading;
        self.new_releases_error = snap.new_releases_error;
        // Update radios and re-apply filter
        if self.radios.len() != snap.radios.len() || self.radios_loading != snap.radios_loading {
            self.radios = snap.radios;
            self.radios_loading = snap.radios_loading;
            self.apply_radio_filter();
        }
        // Update moods
        if self.moods.len() != snap.moods.len() || self.moods_loading != snap.moods_loading {
            self.moods = snap.moods;
            self.moods_loading = snap.moods_loading;
        }
        // Update genres and re-apply filter
        if self.genres.len() != snap.genres.len() || self.genres_loading != snap.genres_loading {
            self.genres = snap.genres;
            self.genres_loading = snap.genres_loading;
            self.apply_genres_filter();
        }

        self.album_detail = snap.album_detail;
        // Don't overwrite album_detail_selected — it's managed client-side
        self.album_detail_loading = snap.album_detail_loading;
        self.artist_detail = snap.artist_detail;
        // Don't overwrite artist_detail_selected or sub_tab — managed client-side
        self.artist_detail_loading = snap.artist_detail_loading;
        self.playlist_detail = snap.playlist_detail;
        // Don't overwrite playlist_detail selected — it's managed client-side via Overlay
        self.playlist_detail_loading = snap.playlist_detail_loading;
        self.genre_detail = snap.genre_detail;
        self.genre_detail_loading = snap.genre_detail_loading;

        if snap.status_msg != self.status_msg {
            self.set_status_msg(snap.status_msg);
        }
        self.login_error = snap.login_error;
        self.login_loading = snap.login_loading;
        // A picker that just opened starts on the profile in use before.
        let picker_opened = self.family_profiles.is_empty() && !snap.family_profiles.is_empty();
        self.family_profiles = snap.family_profiles;
        self.family_profile_previous = snap.family_profile_previous;
        self.family_profile_selected = if picker_opened {
            family_profile_index(&self.family_profiles, self.family_profile_previous)
        } else {
            self.family_profile_selected
                .min(self.family_profiles.len().saturating_sub(1))
        };
        self.family_profile_retry = snap.family_profile_retry;
        self.family_switchable = snap.family_switchable;
        self.user_name = snap.user_name;
        self.is_offline = snap.is_offline;

        // Update playlists and sync into popup if playlist picker is loading
        if !snap.playlists.is_empty() {
            self.playlists = snap.playlists;
            if let Some(ref mut popup) = self.popup {
                if let Some(SubMenu::PlaylistPicker {
                    ref mut playlists,
                    ref mut loading,
                    ..
                }) = popup.sub_menu
                {
                    if *loading {
                        *playlists = self.playlists.clone();
                        *loading = false;
                    }
                }
            }
        }

        // After login transition (Login → Main), reset typing mode
        if prev_screen == Screen::Login && self.screen == Screen::Main {
            self.input_mode = InputMode::Normal;
            // With several Family profiles, say which one a login just loaded
            // (not when this client attaches to an already logged-in daemon).
            if was_logging_in && self.family_switchable {
                if let Some(name) = &self.user_name {
                    self.toast = Some(Toast::new(
                        t().fmt_profile_loaded(name),
                        PROFILE_LOADED_TOAST,
                    ));
                }
            }
        }

        // After logout transition (Main → Login), reset local state
        if prev_screen == Screen::Main && self.screen == Screen::Login {
            self.input_mode = InputMode::Normal;
            self.login_mode = LoginMode::Button;
            self.login_input.clear();
            self.login_cursor = 0;
            self.overlay = None;
            self.overlay_stack.clear();
            self.popup = None;
            self.radio_filter_typing = false;
            self.genres_filter_typing = false;
            self.favorites_filter_typing = false;
            self.offline_filter_typing = false;
            self.offline_detail_filter_input.clear();
            self.offline_detail_filter_typing = false;
            self.playlist_detail_filter_typing = false;
            self.restore_memory(&ViewMemory::default());
        }
    }

    /// Check if a track is in the user's favorites.
    ///
    /// Only `favorite_track_ids` is authoritative: `favorites` holds whatever
    /// the Favorites tab currently displays (e.g. Recently Played).
    pub fn is_track_favorite(&self, track_id: &str) -> bool {
        self.favorite_track_ids.iter().any(|id| id == track_id)
    }

    /// True when this track is the one loaded in the player, playing or paused.
    pub fn is_playing_track(&self, track_id: &str) -> bool {
        self.current_track
            .as_ref()
            .is_some_and(|t| t.track_id == track_id)
    }

    /// Check if an artist is in the user's favorites.
    pub fn is_artist_favorite(&self, artist_id: &str) -> bool {
        self.favorite_artist_ids.iter().any(|id| id == artist_id)
    }

    /// Check if an album is in the user's favorites.
    pub fn is_album_favorite(&self, album_id: &str) -> bool {
        self.favorite_album_ids.iter().any(|id| id == album_id)
    }

    /// Apply the current filter text to the full genres list.
    fn apply_genres_filter(&mut self) {
        if self.genres_filter_input.is_empty() {
            self.genres_filtered = self.genres.clone();
        } else {
            let query = self.genres_filter_input.to_lowercase();
            self.genres_filtered = self
                .genres
                .iter()
                .filter(|g| fuzzy_match(&query, &g.name.to_lowercase()))
                .cloned()
                .collect();
        }
        self.genres_selected = 0;
    }

    /// Apply the current filter text to the full radios list.
    fn apply_radio_filter(&mut self) {
        if self.radio_filter_input.is_empty() {
            self.radios_filtered = self.radios.clone();
        } else {
            let query = self.radio_filter_input.to_lowercase();
            self.radios_filtered = self
                .radios
                .iter()
                .filter(|r| fuzzy_match(&query, &r.title.to_lowercase()))
                .cloned()
                .collect();
        }
        self.radios_selected = 0;
    }

    /// Apply the current filter text to the full favorites list.
    fn apply_favorites_filter(&mut self) {
        let query = self.favorites_filter_input.to_lowercase();
        self.favorites_filtered = self
            .favorites_display
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                query.is_empty()
                    || fuzzy_match(&query, &item.col1.to_lowercase())
                    || fuzzy_match(&query, &item.col2.to_lowercase())
            })
            .map(|(i, item)| (i, item.clone()))
            .collect();
        self.favorites_filter_selected = self
            .favorites_filter_selected
            .min(self.favorites_filtered.len().saturating_sub(1));
    }

    /// Whether a text input currently has focus, so single-letter global
    /// shortcuts (`i`, `?`) must not fire.
    ///
    /// Every filter flag has to be listed here: the guards used to spell the
    /// list out at each call site and `offline_detail_filter_typing` was
    /// missing from it, so typing `i` while filtering inside a downloaded
    /// playlist opened the info modal (issue #28).
    pub fn is_text_input_active(&self) -> bool {
        self.input_mode == InputMode::Typing
            || self.radio_filter_typing
            || self.genres_filter_typing
            || self.favorites_filter_typing
            || self.offline_filter_typing
            || self.offline_detail_filter_typing
            || self.playlist_detail_filter_typing
            || matches!(self.overlay, Some(Overlay::CommandPalette { .. }))
    }

    /// Whether the favorites filter is active (has content or is being typed).
    pub fn favorites_filter_active(&self) -> bool {
        self.favorites_filter_typing || !self.favorites_filter_input.is_empty()
    }

    /// Get the currently selected DisplayItem in the favorites tab, respecting filter state.
    pub fn favorites_selected_item(&self) -> Option<&DisplayItem> {
        if self.favorites_filter_active() {
            self.favorites_filtered
                .get(self.favorites_filter_selected)
                .map(|(_, item)| item)
        } else {
            self.favorites_display.get(self.favorites_selected)
        }
    }

    /// Get the original (daemon-side) index of the currently selected favorites item.
    pub fn favorites_selected_original_index(&self) -> usize {
        if self.favorites_filter_active() {
            self.favorites_filtered
                .get(self.favorites_filter_selected)
                .map(|(i, _)| *i)
                .unwrap_or(0)
        } else {
            self.favorites_selected
        }
    }

    /// Offline tracks matching the filter, paired with their daemon-side index.
    pub fn offline_tracks_filtered(&self) -> Vec<(usize, &OfflineTrack)> {
        self.offline_tracks
            .iter()
            .enumerate()
            .filter(|(_, ot)| {
                self.offline_filter_matches(&[&ot.track.title, &ot.track.artist, &ot.track.album])
            })
            .collect()
    }

    /// Downloaded albums matching the filter, paired with their index.
    pub fn offline_albums_filtered(&self) -> Vec<(usize, &AlbumDetail)> {
        self.offline_albums
            .iter()
            .enumerate()
            .filter(|(_, a)| self.offline_filter_matches(&[&a.title, &a.artist]))
            .collect()
    }

    /// Downloaded playlists matching the filter, paired with their index.
    pub fn offline_playlists_filtered(&self) -> Vec<(usize, &PlaylistDetail)> {
        self.offline_playlists
            .iter()
            .enumerate()
            .filter(|(_, p)| self.offline_filter_matches(&[&p.title, &p.creator]))
            .collect()
    }

    /// Number of rows currently shown by the Offline tab.
    pub fn offline_list_len(&self) -> usize {
        match self.offline_category {
            OfflineCategory::Tracks => self.offline_tracks_filtered().len(),
            OfflineCategory::Albums => self.offline_albums_filtered().len(),
            OfflineCategory::Playlists => self.offline_playlists_filtered().len(),
        }
    }

    /// Cursor position within the rows the Offline tab currently shows.
    pub fn offline_list_selected(&self) -> usize {
        if self.offline_filter_active() {
            self.offline_filter_selected
        } else {
            self.offline_selected
        }
    }

    /// Whether the Offline tab filter is active (typed into, or has content).
    pub fn offline_filter_active(&self) -> bool {
        self.offline_filter_typing || !self.offline_filter_input.is_empty()
    }

    /// True when any of `fields` fuzzy-matches the Offline tab filter.
    fn offline_filter_matches(&self, fields: &[&str]) -> bool {
        if self.offline_filter_input.is_empty() {
            return true;
        }
        let query = self.offline_filter_input.to_lowercase();
        fields
            .iter()
            .any(|f| fuzzy_match(&query, &f.to_lowercase()))
    }

    /// Daemon-side index of the selected offline track, respecting the filter.
    pub fn offline_selected_track_index(&self) -> usize {
        if self.offline_filter_active() {
            self.offline_tracks_filtered()
                .get(self.offline_filter_selected)
                .map(|(i, _)| *i)
                .unwrap_or(0)
        } else {
            self.offline_selected
        }
    }

    /// The offline track under the cursor in the Tracks category.
    pub fn offline_selected_track(&self) -> Option<&OfflineTrack> {
        if self.offline_filter_active() {
            self.offline_tracks_filtered()
                .get(self.offline_filter_selected)
                .map(|(_, ot)| *ot)
        } else {
            self.offline_tracks.get(self.offline_selected)
        }
    }

    /// The album under the cursor in the Albums category, with its index.
    pub fn offline_selected_album(&self) -> Option<(usize, &AlbumDetail)> {
        self.offline_albums_filtered()
            .get(self.offline_list_selected())
            .copied()
    }

    /// The playlist under the cursor in the Playlists category, with its index.
    pub fn offline_selected_playlist(&self) -> Option<(usize, &PlaylistDetail)> {
        self.offline_playlists_filtered()
            .get(self.offline_list_selected())
            .copied()
    }

    /// Tracks of the album/playlist shown in the detail modal, matching its own
    /// filter, paired with their index inside that album/playlist.
    pub fn offline_detail_tracks(&self, playlist: bool, index: usize) -> Vec<(usize, &TrackData)> {
        let tracks: &[TrackData] = if playlist {
            match self.offline_playlists.get(index) {
                Some(p) => &p.tracks,
                None => return Vec::new(),
            }
        } else {
            match self.offline_albums.get(index) {
                Some(a) => &a.tracks,
                None => return Vec::new(),
            }
        };
        let query = self.offline_detail_filter_input.to_lowercase();
        tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                query.is_empty()
                    || fuzzy_match(&query, &t.title.to_lowercase())
                    || fuzzy_match(&query, &t.artist.to_lowercase())
            })
            .collect()
    }

    /// Tracks of the open playlist detail modal matching its `/` filter, in
    /// its sort order, each paired with its original index in the playlist.
    /// Empty filter returns all.
    pub fn playlist_detail_tracks_filtered(&self) -> Vec<(usize, &TrackData)> {
        let Some(detail) = self.playlist_detail.as_ref() else {
            return Vec::new();
        };
        let query = self.playlist_detail_filter_input.to_lowercase();
        self.playlist_detail_sort
            .order(&detail.tracks)
            .into_iter()
            .map(|i| (i, &detail.tracks[i]))
            .filter(|(_, t)| {
                query.is_empty()
                    || fuzzy_match(&query, &t.title.to_lowercase())
                    || fuzzy_match(&query, &t.artist.to_lowercase())
            })
            .collect()
    }

    /// Play the playlist detail's track `index`, queueing the whole playlist in
    /// the on-screen sort order (the `/` filter only narrows what is shown).
    fn play_from_playlist(&self, index: usize) -> Command {
        let order = match (self.playlist_detail_sort, self.playlist_detail.as_ref()) {
            (PlaylistSort::Default, _) | (_, None) => Vec::new(),
            (sort, Some(detail)) => sort.order(&detail.tracks),
        };
        Command::PlayFromPlaylist { index, order }
    }

    /// Title shown by the offline detail modal.
    pub fn offline_detail_title(&self, playlist: bool, index: usize) -> String {
        if playlist {
            self.offline_playlists
                .get(index)
                .map(|p| format!(" {} — {} ", p.title, p.creator))
                .unwrap_or_default()
        } else {
            self.offline_albums
                .get(index)
                .map(|a| format!(" {} — {} ", a.title, a.artist))
                .unwrap_or_default()
        }
    }

    /// Keep the offline cursors inside their lists after a snapshot changed them.
    fn clamp_offline_selection(&mut self) {
        let len = self.offline_list_len();
        self.offline_filter_selected = self.offline_filter_selected.min(len.saturating_sub(1));
        let detail = match self.overlay {
            Some(Overlay::OfflineDetail {
                playlist, index, ..
            }) => Some((playlist, index)),
            _ => None,
        };
        if let Some((playlist, index)) = detail {
            let count = if playlist {
                self.offline_playlists.get(index).map(|p| p.tracks.len())
            } else {
                self.offline_albums.get(index).map(|a| a.tracks.len())
            }
            .unwrap_or(0);
            if let Some(Overlay::OfflineDetail { selected, .. }) = self.overlay.as_mut() {
                *selected = (*selected).min(count.saturating_sub(1));
            }
        }
    }

    /// Progress ratio for the progress bar.
    pub fn progress_percent(&self) -> f64 {
        if self.duration_secs == 0 {
            0.0
        } else {
            self.position_secs as f64 / self.duration_secs as f64
        }
    }

    /// Format position as "m:ss / m:ss".
    pub fn format_position(&self) -> String {
        format!(
            "{}:{:02} / {}:{:02}",
            self.position_secs / 60,
            self.position_secs % 60,
            self.duration_secs / 60,
            self.duration_secs % 60,
        )
    }
}

pub struct Client {
    view: ViewState,
    /// Parsed messages from the daemon, produced by a dedicated reader task.
    /// `read_line` is not cancellation-safe, so it must never be raced against
    /// a timeout on a shared reader — that silently truncates/desyncs the
    /// stream. Reading to completion in its own task and forwarding results
    /// over this channel avoids that entirely.
    server_rx: mpsc::UnboundedReceiver<io::Result<ServerMessage>>,
    writer: tokio::net::unix::OwnedWriteHalf,
    picker: Picker,
    image_tx: mpsc::UnboundedSender<(String, image::DynamicImage)>,
    image_rx: mpsc::UnboundedReceiver<(String, image::DynamicImage)>,
    /// Cache of downloaded images by URL, cleared when leaving overlay pages.
    image_cache: HashMap<String, image::DynamicImage>,
    /// Cell and time of the last left click, for double-click detection.
    last_click: Option<(u16, u16, Instant)>,
    /// Last string written to the terminal title, to avoid rewriting it on
    /// every snapshot (the daemon ticks 4x per second).
    last_terminal_title: String,
    /// Channel for background custom action completion notifications.
    custom_action_tx: mpsc::UnboundedSender<crate::custom_actions::CustomActionEvent>,
    custom_action_rx: mpsc::UnboundedReceiver<crate::custom_actions::CustomActionEvent>,
}

/// Put the tty back in raw mode if something took it out behind our back.
///
/// The terminal-graphics probe (`Picker::from_query_stdio`) reads the reply on
/// a helper thread; when the terminal answers after its timeout, that thread
/// stays blocked on stdin and, on the first key or mouse event, restores the
/// termios it saved *before* raw mode. Echo and line mode come back and every
/// mouse report gets printed as `^[[<35;…M`. Cheap to check every tick.
#[cfg(unix)]
fn ensure_raw_mode() {
    use std::os::unix::io::AsRawFd;
    let fd = io::stdin().as_raw_fd();
    // SAFETY: plain termios calls on our own stdin with a zeroed struct.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) == 0 && t.c_lflag & (libc::ECHO | libc::ICANON) != 0 {
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(fd, libc::TCSANOW, &t);
        }
    }
}

#[cfg(not(unix))]
fn ensure_raw_mode() {}

/// Helper to restore standard terminal mode safely.
pub fn restore_terminal() {
    let mut stdout = io::stdout();
    let _ = stdout.execute(DisableMouseCapture);
    let _ = disable_raw_mode();
    let _ = stdout.execute(LeaveAlternateScreen);
    let _ = stdout.execute(Show);
    let _ = stdout.execute(SetTitle(""));
}

impl Client {
    pub async fn connect() -> Result<Self> {
        let path = socket_path();
        let stream = UnixStream::connect(&path).await?;
        let (read_half, write_half) = stream.into_split();

        // Detect terminal graphics protocol (must happen before alternate screen)
        let picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());

        let (image_tx, image_rx) = mpsc::unbounded_channel();
        let (custom_action_tx, custom_action_rx) = mpsc::unbounded_channel();

        let (server_tx, server_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut reader = BufReader::new(read_half);
            loop {
                match read_line::<ServerMessage, _>(&mut reader).await {
                    Ok(Some(msg)) => {
                        if server_tx.send(Ok(msg)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break, // EOF — daemon disconnected
                    Err(e) => {
                        let _ = server_tx.send(Err(e));
                        break;
                    }
                }
            }
        });

        Ok(Self {
            view: ViewState::awaiting_daemon(),
            server_rx,
            writer: write_half,
            picker,
            image_tx,
            image_rx,
            image_cache: HashMap::new(),
            last_click: None,
            last_terminal_title: String::new(),
            custom_action_tx,
            custom_action_rx,
        })
    }

    /// Get the current cover art URL from album/artist detail overlay.
    fn current_cover_url(&self) -> Option<&str> {
        // Search overlay chain (current + stack) for an active album/artist detail.
        let active = std::iter::once(self.view.overlay.as_ref())
            .chain(self.view.overlay_stack.iter().rev().map(Some))
            .find(|o| {
                matches!(
                    o,
                    Some(Overlay::AlbumDetail { .. }) | Some(Overlay::ArtistDetail)
                )
            });
        match active {
            Some(Some(Overlay::AlbumDetail { .. })) => self
                .view
                .album_detail
                .as_ref()
                .map(|d| d.cover_url.as_str())
                .filter(|u| !u.is_empty()),
            Some(Some(Overlay::ArtistDetail)) => {
                // When browsing Albums/Lives/Other, show selected album cover if available
                let album_cover = match self.view.artist_detail_sub_tab {
                    ArtistSubTab::Albums | ArtistSubTab::Lives | ArtistSubTab::Other => {
                        self.view.artist_detail.as_ref().and_then(|d| {
                            let filtered = d.albums_for_tab(self.view.artist_detail_sub_tab);
                            filtered
                                .get(self.view.artist_detail_selected)
                                .map(|a| a.cover_url.as_str())
                                .filter(|u| !u.is_empty())
                        })
                    }
                    _ => None,
                };
                album_cover.or_else(|| {
                    self.view
                        .artist_detail
                        .as_ref()
                        .map(|d| d.picture_url.as_str())
                        .filter(|u| !u.is_empty())
                })
            }
            _ => None,
        }
    }

    /// Trigger async image fetch if the cover URL changed.
    /// Uses in-memory cache to avoid re-downloading images already seen on this page.
    fn maybe_fetch_cover_image(&mut self) {
        self.maybe_fetch_now_playing_cover();

        let url = match self.current_cover_url() {
            Some(u) => u.to_string(),
            None => {
                // No overlay or no URL — clear detail cover image
                if self.view.cover_image.is_some() {
                    self.view.cover_image = None;
                    self.view.cover_image_url.clear();
                }
                if self.image_cache.len() > 32 {
                    self.image_cache.clear();
                }
                return;
            }
        };

        if url == self.view.cover_image_url {
            return; // Already loaded or loading
        }

        // Mark as loading this URL (prevents re-triggering)
        self.view.cover_image_url = url.clone();
        self.view.cover_image = None;

        // Check cache first — instant display without HTTP fetch
        if let Some(img) = self.image_cache.get(&url) {
            let proto = self.picker.new_resize_protocol(img.clone());
            self.view.cover_image = Some(proto);
            return;
        }

        self.spawn_image_fetch(url);
    }

    /// Fetch the playing track's album cover for the Modern sidebar card.
    fn maybe_fetch_now_playing_cover(&mut self) {
        let url = if self.view.layout_mode.is_modern() && !self.view.is_offline {
            self.view
                .current_track
                .as_ref()
                .map(|t| t.album_picture.as_str())
                .filter(|p| !p.is_empty())
                .map(|pic| {
                    format!(
                        "https://e-cdns-images.dzcdn.net/images/cover/{pic}/264x264-000000-80-0-0.jpg"
                    )
                })
        } else {
            None
        };

        let Some(url) = url else {
            if self.view.now_playing_cover.is_some() {
                self.view.now_playing_cover = None;
                self.view.now_playing_cover_url.clear();
            }
            return;
        };

        if url == self.view.now_playing_cover_url {
            return;
        }

        self.view.now_playing_cover_url = url.clone();
        self.view.now_playing_cover = None;

        if let Some(img) = self.image_cache.get(&url) {
            let proto = self.picker.new_resize_protocol(img.clone());
            self.view.now_playing_cover = Some(proto);
            return;
        }

        self.spawn_image_fetch(url);
    }

    fn spawn_image_fetch(&self, url: String) {
        let tx = self.image_tx.clone();
        tokio::spawn(async move {
            match reqwest::get(&url).await {
                Ok(resp) => {
                    if let Ok(bytes) = resp.bytes().await {
                        if let Ok(img) = image::load_from_memory(&bytes) {
                            let _ = tx.send((url, img));
                        }
                    }
                }
                Err(e) => {
                    debug!("Failed to fetch cover image: {e}");
                }
            }
        });
    }

    /// Build the window/tab title for a track: `deezer-tui: ▶ ♥ Title — Artist`.
    /// The heart is only present when the track is one of the user's favorites.
    ///
    /// Track metadata comes from the Deezer API and is written inside an OSC
    /// escape (`ESC ] 0 ; … BEL`), so it must be stripped of control characters
    /// first — a raw BEL would end the OSC string and let the rest of the name
    /// be parsed by the terminal as escape sequences.
    fn terminal_title(status_icon: &str, track: &TrackData, is_favorite: bool) -> String {
        let heart = if is_favorite { "♥ " } else { "" };
        format!(
            "deezer-tui: {status_icon} {heart}{} — {}",
            sanitize(&track.title),
            sanitize(&track.artist)
        )
    }

    /// Update the terminal emulator window/tab title with current playback info.
    fn update_terminal_title(&mut self) {
        let title = match (&self.view.status, &self.view.current_track) {
            (PlaybackStatus::Playing, Some(track)) => {
                Self::terminal_title("▶", track, self.view.is_track_favorite(&track.track_id))
            }
            (PlaybackStatus::Paused, Some(track)) => {
                Self::terminal_title("⏸", track, self.view.is_track_favorite(&track.track_id))
            }
            _ => "deezer-tui".to_string(),
        };
        if title == self.last_terminal_title {
            return;
        }
        let _ = io::stdout().execute(SetTitle(&title));
        self.last_terminal_title = title;
    }

    async fn send_cmd(&mut self, cmd: &Command) -> std::io::Result<()> {
        use tokio::io::AsyncWriteExt;
        let mut json = serde_json::to_string(cmd)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        json.push('\n');
        self.writer.write_all(json.as_bytes()).await?;
        self.writer.flush().await
    }

    pub async fn run(&mut self, show_updated: bool) -> Result<()> {
        // Setup panic hook to ensure terminal is restored cleanly if a crash occurs
        let default_panic = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            default_panic(info);
        }));

        // Load saved theme and opacity from config
        let config = Config::load();
        if let Some(ref theme_str) = config.theme {
            if let Some(id) = ThemeId::from_str(theme_str) {
                Theme::set(id);
            }
        }
        Theme::set_transparency(config.bg_transparency);

        // Setup terminal
        enable_raw_mode()?;
        io::stdout().execute(EnterAlternateScreen)?;
        io::stdout().execute(EnableMouseCapture)?;
        let backend = CrosstermBackend::new(io::stdout());
        let mut terminal = Terminal::new(backend)?;
        terminal.clear()?;
        self.update_terminal_title();

        // Spawn update check in background (non-blocking)
        let (update_tx, mut update_rx) = mpsc::unbounded_channel::<(String, String)>();
        let update_check = self_update::enabled(config.skip_update_check);
        if update_check {
            let tx = update_tx.clone();
            tokio::spawn(async move {
                if let Some(result) = self_update::check().await {
                    let _ = tx.send(result);
                }
            });
        }
        drop(update_tx); // Drop our copy so the channel closes when the task finishes

        // Wait for initial snapshot from daemon before drawing anything.
        // This avoids a brief flash of the Login screen when the user is already logged in.
        match tokio::time::timeout(Duration::from_secs(3), self.server_rx.recv()).await {
            Ok(Some(Ok(ServerMessage::Snapshot(snap)))) => {
                self.view.update_from_snapshot(snap);
                self.update_terminal_title();
                self.maybe_fetch_cover_image();
            }
            _ => {
                // Timeout, disconnect, or error — proceed with default state
            }
        }

        // Reset login mode when starting on login screen
        if self.view.screen == Screen::Login {
            self.view.login_mode = LoginMode::Button;
        }

        // First launch of a new version (self-update with --updated, or any
        // other install): open the info modal on what changed since the last
        // version seen. Logged-out launches just record the version.
        let last_seen = release_notes::last_seen_version();
        let upgraded = last_seen.as_deref() != Some(env!("CARGO_PKG_VERSION"));
        if (show_updated || upgraded) && self.view.screen == Screen::Main {
            self.view.release_notes = release_notes::notes_since(last_seen.as_deref());
            self.view.overlay = Some(Overlay::Info { scroll: 0 });
        }
        if upgraded {
            release_notes::mark_seen();
        }

        // Main client loop
        let mut running = true;
        let mut send_shutdown = false;
        let mut detached = false;
        let mut update_check_done = !update_check;
        let mut prev_over_image = false;
        let mut saved_memory = self.view.memory();

        while running {
            ensure_raw_mode();

            // Clear expired toast
            if self.view.toast.as_ref().is_some_and(|t| t.is_expired()) {
                self.view.toast = None;
            }

            // Show toast notifications for finished custom actions
            while let Ok(evt) = self.custom_action_rx.try_recv() {
                self.view.toast = Some(if evt.ok {
                    Toast::new(evt.message, Duration::from_secs(4))
                } else {
                    Toast::error(evt.message, Duration::from_secs(6))
                });
            }

            // On image-capable terminals (sixel/kitty), a modal drawn over the
            // cover image can leave remnants when it closes — the buffer diff
            // skips re-emitting the image. Force a full redraw on the frame right
            // after such a layer closes.
            // On detail pages `overlay` is the detail itself, so only count
            // layers drawn ON TOP of it: a popup, or a modal overlay that
            // replaces the detail (which then sits in `overlay_stack`).
            let over_detail_image = self.view.cover_image.is_some()
                && (self.view.popup.is_some()
                    || !matches!(
                        self.view.overlay,
                        Some(Overlay::AlbumDetail { .. }) | Some(Overlay::ArtistDetail)
                    ));
            let over_sidebar_image = self.view.sidebar_visible
                && self.view.now_playing_cover.is_some()
                && (self.view.popup.is_some() || self.view.has_modal_overlay());
            let over_image = over_detail_image || over_sidebar_image;
            if prev_over_image && !over_image {
                terminal.clear()?;
            }
            prev_over_image = over_image;

            terminal.draw(|frame| {
                ui::draw(frame, &mut self.view);
            })?;

            // Poll for input events (non-blocking with short timeout)
            if event::poll(TICK_RATE)? {
                let action = match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => self.handle_key(key),
                    Event::Mouse(mouse) => self.handle_mouse(mouse),
                    _ => KeyAction::Continue,
                };

                match action {
                    KeyAction::Continue => {}
                    KeyAction::Quit => {
                        send_shutdown = true;
                        running = false;
                    }
                    KeyAction::Detach => {
                        detached = true;
                        running = false;
                    }
                    KeyAction::SendCommand(cmd) => {
                        if let Err(e) = self.send_cmd(&cmd).await {
                            debug!("Send command error: {e}");
                            self.view
                                .set_status_msg(Some(t().daemon_disconnected.into()));
                            running = false;
                        }
                    }
                    KeyAction::MultiCommand(cmds) => {
                        for cmd in &cmds {
                            if let Err(e) = self.send_cmd(cmd).await {
                                debug!("Send command error: {e}");
                                self.view
                                    .set_status_msg(Some(t().daemon_disconnected.into()));
                                running = false;
                                break;
                            }
                        }
                    }
                    KeyAction::WebLogin => {
                        // Suspend TUI
                        restore_terminal();
                        drop(terminal);

                        // Run browser login (blocking)
                        let result = crate::web_login::login_via_browser();

                        // Resume TUI
                        enable_raw_mode()?;
                        io::stdout().execute(EnterAlternateScreen)?;
                        io::stdout().execute(EnableMouseCapture)?;
                        terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
                        terminal.clear()?;
                        self.update_terminal_title();

                        if let Ok(Some(arl)) = result {
                            self.view.login_loading = true;
                            self.send_cmd(&Command::Login { arl }).await?;
                        }
                    }
                    KeyAction::PerformUpdate {
                        version,
                        download_url,
                    } => {
                        // Show "Downloading..." overlay and redraw
                        self.view.overlay = Some(Overlay::Updating {
                            version: version.clone(),
                            progress_msg: t().update_downloading.into(),
                        });
                        terminal.draw(|frame| {
                            ui::draw(frame, &mut self.view);
                        })?;

                        // Suspend TUI so sudo can prompt for password if needed
                        restore_terminal();
                        drop(terminal);

                        let update_result = self_update::install(&download_url).await;

                        // Always re-create terminal (borrow checker requires it)
                        enable_raw_mode()?;
                        io::stdout().execute(EnterAlternateScreen)?;
                        io::stdout().execute(EnableMouseCapture)?;
                        terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
                        terminal.clear()?;
                        self.update_terminal_title();

                        match update_result {
                            Ok(binary_path) => {
                                // Restore terminal before exec
                                restore_terminal();

                                // Shut down the daemon and wait for it to actually exit
                                let _ = self.send_cmd(&Command::Shutdown).await;
                                wait_for_daemon_exit().await;

                                // Try to exec into the new binary (replaces this process)
                                #[cfg(unix)]
                                {
                                    use std::os::unix::process::CommandExt;
                                    let err = std::process::Command::new(&binary_path)
                                        .arg("--updated")
                                        .exec();
                                    // exec() only returns on error
                                    eprintln!("Failed to restart: {err}");
                                    eprintln!("{}", t().update_restart_manually);
                                }

                                #[cfg(not(unix))]
                                {
                                    eprintln!("{}", t().update_restart_manually);
                                    let _ = binary_path;
                                }

                                running = false;
                            }
                            Err(e) => {
                                self.view.overlay = None;
                                self.view.toast = Some(Toast::error(
                                    format!("{}: {e}", t().update_failed),
                                    Duration::from_secs(5),
                                ));
                            }
                        }
                    }
                }

                // Check if overlay changed (may need new cover image)
                self.maybe_fetch_cover_image();
            }

            // Send any queued navigation overlay commands to the daemon
            let nav_cmds: Vec<Command> = self.view.nav_commands.drain(..).collect();
            for cmd in &nav_cmds {
                if let Err(e) = self.send_cmd(cmd).await {
                    debug!("Send nav command error: {e}");
                    self.view
                        .set_status_msg(Some(t().daemon_disconnected.into()));
                    running = false;
                    break;
                }
            }

            // Saved as it changes: closing the window kills the client without
            // giving it a chance to save on exit.
            if running && self.view.synced_with_daemon && self.view.screen == Screen::Main {
                let memory = self.view.memory();
                if memory != saved_memory {
                    let cmd = Command::SaveViewMemory {
                        memory: Box::new(memory.clone()),
                    };
                    if let Err(e) = self.send_cmd(&cmd).await {
                        debug!("Send view memory error: {e}");
                    }
                    saved_memory = memory;
                }
            }

            if !running {
                break;
            }

            // Drain any messages from daemon (non-blocking; reading happens in
            // the dedicated task spawned in `connect`, never raced against a
            // timeout here).
            match self.server_rx.try_recv() {
                Ok(Ok(ServerMessage::Snapshot(snap))) => {
                    let was_synced = self.view.synced_with_daemon;
                    let prev_screen = self.view.screen;
                    self.view.update_from_snapshot(snap);
                    if !was_synced
                        || (prev_screen == Screen::Main && self.view.screen == Screen::Login)
                    {
                        saved_memory = self.view.memory();
                    }
                    self.update_terminal_title();
                    self.maybe_fetch_cover_image();
                }
                Ok(Ok(ServerMessage::Error(err))) => {
                    self.view.set_status_msg(Some(format!("Error: {err}")));
                }
                Ok(Err(e)) => {
                    debug!("Read error from daemon: {e}");
                    self.view
                        .set_status_msg(Some(format!("Communication error: {e}")));
                }
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    // Daemon disconnected
                    self.view
                        .set_status_msg(Some(t().daemon_disconnected.into()));
                    running = false;
                }
                Err(mpsc::error::TryRecvError::Empty) => {
                    // No data available, continue
                }
            }

            // Check for completed image fetches
            while let Ok((url, img)) = self.image_rx.try_recv() {
                self.image_cache.insert(url.clone(), img.clone());
                if url == self.view.cover_image_url {
                    let proto = self.picker.new_resize_protocol(img.clone());
                    self.view.cover_image = Some(proto);
                }
                if url == self.view.now_playing_cover_url {
                    let proto = self.picker.new_resize_protocol(img);
                    self.view.now_playing_cover = Some(proto);
                }
            }

            // Check for update availability (background check result)
            if !update_check_done {
                if let Ok((version, download_url)) = update_rx.try_recv() {
                    if self.view.overlay.is_none() {
                        self.view.overlay = Some(Overlay::UpdateAvailable {
                            version,
                            download_url,
                            selected: 0,
                        });
                    }
                    update_check_done = true;
                }
            }
        }

        // Restore terminal
        restore_terminal();

        if send_shutdown {
            let _ = self.send_cmd(&Command::Shutdown).await;
        } else if detached {
            eprintln!("{}", t().detach_message);
        }

        Ok(())
    }

    fn handle_key(&mut self, key: KeyEvent) -> KeyAction {
        debug!(?key, "client key event");

        // Ctrl+C always detaches (daemon keeps playing)
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return KeyAction::Detach;
        }

        let popup_typing = self
            .view
            .popup
            .as_ref()
            .and_then(|p| p.sub_menu.as_ref())
            .is_some_and(|sm| {
                matches!(
                    sm,
                    SubMenu::CreatePlaylistInput { .. } | SubMenu::RenamePlaylistInput { .. }
                ) || matches!(
                    sm,
                    SubMenu::PlaylistPicker {
                        filter_typing: true,
                        ..
                    }
                )
            });

        let drawer_mnemonics = crate::ui::sidebar::drawer_mnemonics_active(&self.view);

        // ? : toggle help overlay (not during text input or narrow sidebar drawer)
        if key.code == KeyCode::Char('?')
            && self.view.screen == Screen::Main
            && !self.view.is_text_input_active()
            && !popup_typing
            && !drawer_mnemonics
        {
            if matches!(self.view.overlay, Some(Overlay::Help { .. })) {
                self.view.pop_overlay();
            } else {
                self.view.push_overlay(Overlay::Help { scroll: 0 });
            }
            return KeyAction::Continue;
        }

        // Home / End / PageUp / PageDown: jump within the focused list. With
        // no list on screen the key falls through, for modals that scroll.
        if matches!(
            key.code,
            KeyCode::Home | KeyCode::End | KeyCode::PageUp | KeyCode::PageDown
        ) && self.view.screen == Screen::Main
            && !self.view.is_text_input_active()
            && !popup_typing
        {
            if let Some(action) = self.jump_in_list(key.code) {
                return action;
            }
        }

        // e : toggle equalizer (not during text input or narrow sidebar drawer), from any page
        if key.code == KeyCode::Char('e')
            && self.view.screen == Screen::Main
            && !self.view.is_text_input_active()
            && !popup_typing
            && !drawer_mnemonics
        {
            if matches!(self.view.overlay, Some(Overlay::Equalizer { .. })) {
                self.view.pop_overlay();
            } else {
                self.view.push_overlay(Overlay::Equalizer { column: 1 });
            }
            return KeyAction::Continue;
        }

        // i : toggle info modal (not during text input or narrow sidebar drawer)
        if key.code == KeyCode::Char('i')
            && self.view.screen == Screen::Main
            && !self.view.is_text_input_active()
            && !popup_typing
            && !drawer_mnemonics
        {
            if matches!(self.view.overlay, Some(Overlay::Info { .. })) {
                self.view.pop_overlay();
            } else {
                self.view.push_overlay(Overlay::Info { scroll: 0 });
            }
            return KeyAction::Continue;
        }

        // Ctrl+O : toggle settings overlay
        if key.code == KeyCode::Char('o') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if matches!(self.view.overlay, Some(Overlay::Settings { .. })) {
                self.view.pop_overlay();
            } else {
                self.view.push_overlay(Overlay::Settings { selected: 0 });
            }
            return KeyAction::Continue;
        }

        // Ctrl+P : toggle global quick-jump command palette
        if key.code == KeyCode::Char('p')
            && key.modifiers.contains(KeyModifiers::CONTROL)
            && self.view.screen == Screen::Main
            && self.view.popup.is_none()
        {
            if matches!(self.view.overlay, Some(Overlay::CommandPalette { .. })) {
                self.view.pop_overlay();
                return KeyAction::Continue;
            }
            self.view.blur_inputs();
            self.view.sidebar_focused = false;
            self.view.sidebar_drawer_open = false;
            self.view.push_overlay(Overlay::CommandPalette {
                query: String::new(),
                selected: 0,
            });
            if !self.view.is_offline && self.view.playlists.is_empty() {
                return KeyAction::SendCommand(Command::RequestPlaylists);
            }
            return KeyAction::Continue;
        }

        // Ctrl+F: enter search/filter mode (same as /)
        if key.code == KeyCode::Char('f') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.view.screen == Screen::Main {
                self.view.sidebar_focused = false;
                self.view.sidebar_drawer_open = false;
                self.view.queue_focused = false;
                self.view.focus_filter_input();
            }
            return KeyAction::Continue;
        }

        // Ctrl+B: toggle vertical sidebar in Modern layout (or drawer on narrow screens)
        if key.code == KeyCode::Char('b')
            && key.modifiers.contains(KeyModifiers::CONTROL)
            && self.view.screen == Screen::Main
            && self.view.layout_mode.is_modern()
            && self.view.overlay.is_none()
            && self.view.popup.is_none()
            && !self.view.is_text_input_active()
        {
            self.toggle_sidebar_or_drawer();
            return KeyAction::Continue;
        }

        // Ctrl+L: toggle favorite for the album or artist of the open page
        if key.code == KeyCode::Char('l') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if self.view.screen == Screen::Main {
                return self.toggle_like_open_page();
            }
            return KeyAction::Continue;
        }

        // Ctrl+Right: seek forward 10s
        if key.code == KeyCode::Right && key.modifiers.contains(KeyModifiers::CONTROL) {
            return KeyAction::SendCommand(Command::SeekForward { secs: 10 });
        }

        // Ctrl+Left: seek backward 10s
        if key.code == KeyCode::Left && key.modifiers.contains(KeyModifiers::CONTROL) {
            return KeyAction::SendCommand(Command::SeekBackward { secs: 10 });
        }

        // Ctrl+Z: detach (daemon keeps playing)
        #[cfg(unix)]
        if matches!(key.code, KeyCode::Char('z') | KeyCode::Char('Z'))
            && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            return KeyAction::Detach;
        }

        // User-configured custom action hooks (`1`..`9` in config.json).
        // Handled centrally so every list/detail view is covered without ever
        // colliding with built-in shortcuts.
        if let KeyCode::Char(c) = key.code {
            if self.view.screen == Screen::Main
                && !self.view.is_text_input_active()
                && !popup_typing
                && !drawer_mnemonics
                && self.view.popup.is_none()
                && !self.view.has_modal_overlay()
                && !((self.view.sidebar_visible || self.view.sidebar_drawer_open)
                    && self.view.sidebar_focused)
            {
                if let Some((k, cmd)) = self.lookup_custom_action(c, key.modifiers) {
                    if let Some(target) = self.focused_action_target() {
                        self.run_custom_action(k, cmd, target);
                    }
                    return KeyAction::Continue;
                }
            }
        }

        match self.view.screen {
            Screen::Login => self.handle_login_key(key),
            Screen::Main => self.handle_main_key(key),
        }
    }

    fn handle_login_key(&mut self, key: KeyEvent) -> KeyAction {
        if self.view.login_loading {
            return KeyAction::Continue;
        }

        if key.code == KeyCode::Char('p') && self.view.family_profile_retry {
            self.view.login_loading = true;
            return KeyAction::SendCommand(Command::ChooseFamilyProfile);
        }
        if !self.view.family_profiles.is_empty() {
            return handle_family_profile_key(&mut self.view, key);
        }
        match self.view.login_mode {
            LoginMode::Button => match key.code {
                KeyCode::Enter => KeyAction::WebLogin,
                KeyCode::Char('w') => {
                    self.view.login_mode = LoginMode::ArlInput;
                    self.view.login_input.clear();
                    self.view.login_cursor = 0;
                    KeyAction::Continue
                }
                KeyCode::Esc => KeyAction::Quit,
                _ => KeyAction::Continue,
            },
            LoginMode::ArlInput => match key.code {
                KeyCode::Esc => {
                    self.view.login_mode = LoginMode::Button;
                    self.view.login_input.clear();
                    self.view.login_cursor = 0;
                    KeyAction::Continue
                }
                KeyCode::Enter => {
                    if !self.view.login_input.is_empty() {
                        let arl = self.view.login_input.clone();
                        self.view.login_loading = true;
                        KeyAction::SendCommand(Command::Login { arl })
                    } else {
                        KeyAction::Continue
                    }
                }
                KeyCode::Char(c) => {
                    self.view.login_input.insert(self.view.login_cursor, c);
                    self.view.login_cursor += 1;
                    KeyAction::Continue
                }
                _ if is_clear_input_key(key) => {
                    self.view.login_input.clear();
                    self.view.login_cursor = 0;
                    KeyAction::Continue
                }
                KeyCode::Backspace => {
                    if self.view.login_cursor > 0 {
                        self.view.login_cursor -= 1;
                        self.view.login_input.remove(self.view.login_cursor);
                    }
                    KeyAction::Continue
                }
                KeyCode::Left => {
                    self.view.login_cursor = self.view.login_cursor.saturating_sub(1);
                    KeyAction::Continue
                }
                KeyCode::Right => {
                    if self.view.login_cursor < self.view.login_input.len() {
                        self.view.login_cursor += 1;
                    }
                    KeyAction::Continue
                }
                _ => KeyAction::Continue,
            },
        }
    }

    fn handle_main_key(&mut self, key: KeyEvent) -> KeyAction {
        // Ctrl+Q: quit from anywhere (send Shutdown to daemon)
        if key.code == KeyCode::Char('q') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return KeyAction::Quit;
        }

        // Popup mode takes priority over overlays (popups can open on top of overlays)
        if self.view.popup.is_some() {
            return self.handle_popup_key(key);
        }

        // Ctrl+Space: open manage popup for currently playing track (global)
        if key.code == KeyCode::Char(' ') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if let Some(ref track) = self.view.current_track {
                let is_fav = self.view.is_track_favorite(&track.track_id);
                self.view.popup = Some(PopupMenu::manage_only(track.clone(), is_fav));
            }
            return KeyAction::Continue;
        }

        // Overlay mode — intercept all keys
        if self.view.overlay.is_some() {
            return self.handle_overlay_key(key);
        }

        // Typing mode (search input)
        if self.view.input_mode == InputMode::Typing {
            match key.code {
                KeyCode::Esc => {
                    self.view.input_mode = InputMode::Normal;
                    return KeyAction::Continue;
                }
                KeyCode::Tab | KeyCode::BackTab if self.view.layout_mode.is_modern() => {
                    self.view.input_mode = InputMode::Normal;
                    self.view.sync_sidebar_selection();
                    if !self.view.sidebar_visible {
                        self.view.sidebar_drawer_open = true;
                    }
                    self.view.sidebar_focused = true;
                    return KeyAction::Continue;
                }
                KeyCode::Enter => {
                    self.view.input_mode = InputMode::Normal;
                    if !self.view.search_input.trim().is_empty() {
                        let query = self.view.search_input.clone();
                        return KeyAction::SendCommand(Command::Search { query });
                    }
                    self.view.search_input.clear();
                    if !self.view.search_display.is_empty() || self.view.search_loading {
                        self.view.search_display.clear();
                        self.view.search_results.clear();
                        self.view.search_selected = 0;
                        self.view.search_loading = false;
                        return KeyAction::SendCommand(Command::Search {
                            query: String::new(),
                        });
                    }
                    return KeyAction::Continue;
                }
                _ if is_clear_input_key(key) => {
                    self.view.search_input.clear();
                    return KeyAction::Continue;
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.view.search_input.push(c);
                    return KeyAction::Continue;
                }
                KeyCode::Backspace => {
                    self.view.search_input.pop();
                    return KeyAction::Continue;
                }
                _ => return KeyAction::Continue,
            }
        }

        // Favorites filter typing mode
        if self.view.favorites_filter_typing {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    self.view.favorites_filter_typing = false;
                    return KeyAction::Continue;
                }
                KeyCode::Tab | KeyCode::BackTab if self.view.layout_mode.is_modern() => {
                    self.view.favorites_filter_typing = false;
                    self.focus_modern_sidebar();
                    return KeyAction::Continue;
                }
                _ if is_clear_input_key(key) => {
                    self.view.favorites_filter_input.clear();
                    self.view.apply_favorites_filter();
                    return KeyAction::Continue;
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.view.favorites_filter_input.push(c);
                    self.view.apply_favorites_filter();
                    return KeyAction::Continue;
                }
                KeyCode::Backspace => {
                    self.view.favorites_filter_input.pop();
                    self.view.apply_favorites_filter();
                    return KeyAction::Continue;
                }
                _ => return KeyAction::Continue,
            }
        }

        // Downloads filter typing mode
        if self.view.offline_filter_typing {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    self.view.offline_filter_typing = false;
                    return KeyAction::Continue;
                }
                KeyCode::Tab | KeyCode::BackTab if self.view.layout_mode.is_modern() => {
                    self.view.offline_filter_typing = false;
                    self.focus_modern_sidebar();
                    return KeyAction::Continue;
                }
                _ if is_clear_input_key(key) => {
                    self.view.offline_filter_input.clear();
                    self.view.offline_filter_selected = 0;
                    return KeyAction::Continue;
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.view.offline_filter_input.push(c);
                    self.view.offline_filter_selected = 0;
                    return KeyAction::Continue;
                }
                KeyCode::Backspace => {
                    self.view.offline_filter_input.pop();
                    self.view.offline_filter_selected = 0;
                    return KeyAction::Continue;
                }
                _ => return KeyAction::Continue,
            }
        }

        // Radio filter typing mode
        if self.view.radio_filter_typing {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    self.view.radio_filter_typing = false;
                    return KeyAction::Continue;
                }
                KeyCode::Tab | KeyCode::BackTab if self.view.layout_mode.is_modern() => {
                    self.view.radio_filter_typing = false;
                    self.focus_modern_sidebar();
                    return KeyAction::Continue;
                }
                _ if is_clear_input_key(key) => {
                    self.view.radio_filter_input.clear();
                    self.view.apply_radio_filter();
                    return KeyAction::Continue;
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.view.radio_filter_input.push(c);
                    self.view.apply_radio_filter();
                    return KeyAction::Continue;
                }
                KeyCode::Backspace => {
                    self.view.radio_filter_input.pop();
                    self.view.apply_radio_filter();
                    return KeyAction::Continue;
                }
                _ => return KeyAction::Continue,
            }
        }

        // Genres filter typing mode
        if self.view.genres_filter_typing {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    self.view.genres_filter_typing = false;
                    return KeyAction::Continue;
                }
                KeyCode::Tab | KeyCode::BackTab if self.view.layout_mode.is_modern() => {
                    self.view.genres_filter_typing = false;
                    self.focus_modern_sidebar();
                    return KeyAction::Continue;
                }
                _ if is_clear_input_key(key) => {
                    self.view.genres_filter_input.clear();
                    self.view.apply_genres_filter();
                    return KeyAction::Continue;
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.view.genres_filter_input.push(c);
                    self.view.apply_genres_filter();
                    return KeyAction::Continue;
                }
                KeyCode::Backspace => {
                    self.view.genres_filter_input.pop();
                    self.view.apply_genres_filter();
                    return KeyAction::Continue;
                }
                _ => return KeyAction::Continue,
            }
        }

        // Normal mode — when the docked queue side panel has keyboard focus
        if self.view.queue_visible && self.view.queue_focused {
            match key.code {
                KeyCode::Esc => {
                    self.view.queue_focused = false;
                    return KeyAction::Continue;
                }
                KeyCode::Tab => {
                    self.view.queue_focused = false;
                    self.view.sync_sidebar_selection();
                    if !self.view.sidebar_visible {
                        self.view.sidebar_drawer_open = true;
                    }
                    self.view.sidebar_focused = true;
                    return KeyAction::Continue;
                }
                KeyCode::BackTab => {
                    self.view.queue_focused = false;
                    return KeyAction::Continue;
                }
                code if self.view.is_nav_left(code) => {
                    self.view.queue_focused = false;
                    return KeyAction::Continue;
                }
                code if self.view.is_nav_up(code) => {
                    self.view.queue_selected = self.view.queue_selected.saturating_sub(1);
                    return KeyAction::Continue;
                }
                code if self.view.is_nav_down(code) => {
                    if !self.view.queue.is_empty() {
                        self.view.queue_selected =
                            (self.view.queue_selected + 1).min(self.view.queue.len() - 1);
                    }
                    return KeyAction::Continue;
                }
                KeyCode::Enter => {
                    if !self.view.queue.is_empty() {
                        let index = self.view.queue_selected.min(self.view.queue.len() - 1);
                        return KeyAction::SendCommand(Command::PlayFromQueue { index });
                    }
                    return KeyAction::Continue;
                }
                KeyCode::Delete | KeyCode::Backspace | KeyCode::Char('d') => {
                    if !self.view.queue.is_empty() {
                        let index = self.view.queue_selected.min(self.view.queue.len() - 1);
                        if self.view.queue_selected > 0
                            && self.view.queue_selected >= self.view.queue.len().saturating_sub(1)
                        {
                            self.view.queue_selected -= 1;
                        }
                        return KeyAction::SendCommand(Command::RemoveFromQueue { index });
                    }
                    return KeyAction::Continue;
                }
                KeyCode::Char('w') => {
                    self.view.queue_docked = false;
                    self.view.queue_focused = false;
                    return KeyAction::Continue;
                }
                KeyCode::Char('x') => {
                    if let Some(track) = self.view.queue.get(self.view.queue_selected).cloned() {
                        let is_fav = self.view.is_track_favorite(&track.track_id);
                        self.view.popup = Some(PopupMenu::manage_only(track, is_fav));
                    }
                    return KeyAction::Continue;
                }
                KeyCode::Char('/') => {
                    self.view.queue_focused = false;
                    self.view.focus_filter_input();
                    return KeyAction::Continue;
                }
                _ => {}
            }
        }

        // Normal mode — when the Modern vertical sidebar (docked or drawer) has focus
        if (self.view.sidebar_visible || self.view.sidebar_drawer_open) && self.view.sidebar_focused
        {
            let items = SidebarItem::all(self.view.is_offline);
            // Narrow-window temporary drawer: single-letter underlined mnemonics
            // jump directly to sections and suppress all global shortcuts.
            if crate::ui::sidebar::drawer_mnemonics_active(&self.view) {
                match key.code {
                    KeyCode::Tab | KeyCode::BackTab | KeyCode::Esc => {
                        self.view.sidebar_focused = false;
                        self.view.sidebar_drawer_open = false;
                        return KeyAction::Continue;
                    }
                    KeyCode::Up => {
                        self.view.sidebar_selected = self.view.sidebar_selected.saturating_sub(1);
                        return KeyAction::Continue;
                    }
                    KeyCode::Down => {
                        if !items.is_empty() {
                            self.view.sidebar_selected =
                                (self.view.sidebar_selected + 1).min(items.len() - 1);
                        }
                        return KeyAction::Continue;
                    }
                    KeyCode::Enter | KeyCode::Right => {
                        if let Some(&item) = items.get(self.view.sidebar_selected) {
                            return self.activate_sidebar_item(item);
                        }
                        self.view.sidebar_focused = false;
                        self.view.sidebar_drawer_open = false;
                        return KeyAction::Continue;
                    }
                    KeyCode::Char(c)
                        if !key.modifiers.contains(KeyModifiers::CONTROL)
                            && !key.modifiers.contains(KeyModifiers::ALT) =>
                    {
                        if let Some(item) =
                            crate::ui::sidebar::find_by_accelerator(self.view.is_offline, c)
                        {
                            return self.activate_sidebar_item(item);
                        }
                        return KeyAction::Continue;
                    }
                    _ => return KeyAction::Continue,
                }
            }

            match key.code {
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Esc => {
                    self.view.sidebar_focused = false;
                    self.view.sidebar_drawer_open = false;
                    return KeyAction::Continue;
                }
                KeyCode::Char('/') => {
                    self.view.sidebar_focused = false;
                    self.view.sidebar_drawer_open = false;
                    self.view.focus_filter_input();
                    return KeyAction::Continue;
                }
                code if self.view.is_nav_up(code) => {
                    let prev = self.view.sidebar_selected;
                    self.view.sidebar_selected = self.view.sidebar_selected.saturating_sub(1);
                    if !self.view.sidebar_drawer_open && self.view.sidebar_selected != prev {
                        if let Some(&item) = items.get(self.view.sidebar_selected) {
                            return self.sidebar_item_action(item);
                        }
                    }
                    return KeyAction::Continue;
                }
                code if self.view.is_nav_down(code) => {
                    let prev = self.view.sidebar_selected;
                    if !items.is_empty() {
                        self.view.sidebar_selected =
                            (self.view.sidebar_selected + 1).min(items.len() - 1);
                    }
                    if !self.view.sidebar_drawer_open && self.view.sidebar_selected != prev {
                        if let Some(&item) = items.get(self.view.sidebar_selected) {
                            return self.sidebar_item_action(item);
                        }
                    }
                    return KeyAction::Continue;
                }
                KeyCode::Enter => {
                    if let Some(&item) = items.get(self.view.sidebar_selected) {
                        return self.activate_sidebar_item(item);
                    }
                    self.view.sidebar_focused = false;
                    self.view.sidebar_drawer_open = false;
                    return KeyAction::Continue;
                }
                code if self.view.is_nav_right(code) => {
                    if let Some(&item) = items.get(self.view.sidebar_selected) {
                        return self.activate_sidebar_item(item);
                    }
                    self.view.sidebar_focused = false;
                    self.view.sidebar_drawer_open = false;
                    return KeyAction::Continue;
                }
                // Let global playback / overlay shortcuts fall through below.
                _ => {}
            }
        }

        // Normal mode
        match key.code {
            // Modern layout: Tab always targets the sidebar (focuses it when
            // docked, or toggles it open as a drawer overlay when narrow/collapsed).
            KeyCode::Tab if self.view.layout_mode.is_modern() => {
                if self.view.queue_visible && !self.view.queue_focused {
                    self.view.queue_focused = true;
                    if !self.view.queue.is_empty() {
                        self.view.queue_selected =
                            self.view.queue_selected.min(self.view.queue.len() - 1);
                    }
                } else if self.view.sidebar_visible {
                    self.view.sync_sidebar_selection();
                    self.view.sidebar_focused = true;
                } else {
                    self.view.sync_sidebar_selection();
                    self.view.sidebar_drawer_open = true;
                    self.view.sidebar_focused = true;
                }
                KeyAction::Continue
            }
            KeyCode::BackTab if self.view.layout_mode.is_modern() => {
                if self.view.sidebar_visible {
                    self.view.sync_sidebar_selection();
                    self.view.sidebar_focused = true;
                } else {
                    self.view.sync_sidebar_selection();
                    self.view.sidebar_drawer_open = true;
                    self.view.sidebar_focused = true;
                }
                KeyAction::Continue
            }
            // Tab navigation (disabled in offline mode — only Offline tab available)
            KeyCode::Tab | KeyCode::BackTab if self.view.is_offline => KeyAction::Continue,
            KeyCode::Tab => KeyAction::SendCommand(Command::NextTab),
            KeyCode::BackTab => KeyAction::SendCommand(Command::PrevTab),

            // Enter search/filter typing mode
            KeyCode::Char('/') => {
                self.view.focus_filter_input();
                KeyAction::Continue
            }

            // Open track context menu
            KeyCode::Char('x') => {
                self.open_item_popup();
                KeyAction::Continue
            }

            // Open album detail page
            KeyCode::Char('a') => self.open_album_detail(),

            // Open artist detail page
            KeyCode::Char('t') => self.open_artist_detail(),

            // Open waiting list (docked side panel on wide Modern screens, modal otherwise)
            KeyCode::Char('w') => self.toggle_waiting_list(),

            // Category navigation (h/l or left/right).
            // - In Modern Search without results: sub-sections are hidden and cannot be cycled.
            // - In Modern wide layout (docked sidebar): Left/h focuses the sidebar.
            // - In Modern narrow/collapsed layout or Classic: Left/Right cycles sub-sections.
            code if self.view.is_nav_left(code) => {
                let search_without_results = self.view.layout_mode.is_modern()
                    && self.view.active_tab == ActiveTab::Search
                    && self.view.search_display.is_empty();
                if self.view.has_docked_sidebar()
                    && (self.view.active_tab != ActiveTab::Search || search_without_results)
                {
                    self.view.sync_sidebar_selection();
                    self.view.sidebar_focused = true;
                    KeyAction::Continue
                } else if search_without_results {
                    KeyAction::Continue
                } else {
                    KeyAction::SendCommand(Command::PrevCategory)
                }
            }
            code if self.view.is_nav_right(code) => {
                let search_without_results = self.view.layout_mode.is_modern()
                    && self.view.active_tab == ActiveTab::Search
                    && self.view.search_display.is_empty();
                if self.view.queue_visible
                    && (self.view.active_tab != ActiveTab::Search || search_without_results)
                {
                    self.view.queue_focused = true;
                    if !self.view.queue.is_empty() {
                        self.view.queue_selected =
                            self.view.queue_selected.min(self.view.queue.len() - 1);
                    }
                    KeyAction::Continue
                } else if search_without_results
                    || (self.view.has_docked_sidebar() && self.view.active_tab != ActiveTab::Search)
                {
                    KeyAction::Continue
                } else {
                    KeyAction::SendCommand(Command::NextCategory)
                }
            }

            // List navigation
            code if self.view.is_nav_up(code) => {
                if self.view.active_tab == ActiveTab::Explore {
                    match self.view.explore_category {
                        ExploreCategory::Moods => {
                            self.view.moods_selected = self.view.moods_selected.saturating_sub(1);
                        }
                        ExploreCategory::Categories => {
                            self.view.genres_selected = self.view.genres_selected.saturating_sub(1);
                        }
                        ExploreCategory::Radios => {
                            self.view.radios_selected = self.view.radios_selected.saturating_sub(1);
                        }
                        ExploreCategory::Discovery => {
                            return KeyAction::SendCommand(Command::SelectUp);
                        }
                    }
                    return KeyAction::Continue;
                }
                if self.view.active_tab == ActiveTab::Downloads && self.view.offline_filter_active()
                {
                    self.view.offline_filter_selected =
                        self.view.offline_filter_selected.saturating_sub(1);
                    return KeyAction::Continue;
                }
                if self.view.active_tab == ActiveTab::Favorites
                    && self.view.favorites_filter_active()
                {
                    self.view.favorites_filter_selected =
                        self.view.favorites_filter_selected.saturating_sub(1);
                    return KeyAction::Continue;
                }
                KeyAction::SendCommand(Command::SelectUp)
            }
            code if self.view.is_nav_down(code) => {
                if self.view.active_tab == ActiveTab::Explore {
                    match self.view.explore_category {
                        ExploreCategory::Moods => {
                            if !self.view.moods.is_empty() {
                                self.view.moods_selected =
                                    (self.view.moods_selected + 1).min(self.view.moods.len() - 1);
                            }
                        }
                        ExploreCategory::Categories => {
                            if !self.view.genres_filtered.is_empty() {
                                self.view.genres_selected = (self.view.genres_selected + 1)
                                    .min(self.view.genres_filtered.len() - 1);
                            }
                        }
                        ExploreCategory::Radios => {
                            if !self.view.radios_filtered.is_empty() {
                                self.view.radios_selected = (self.view.radios_selected + 1)
                                    .min(self.view.radios_filtered.len() - 1);
                            }
                        }
                        ExploreCategory::Discovery => {
                            return KeyAction::SendCommand(Command::SelectDown);
                        }
                    }
                    return KeyAction::Continue;
                }
                if self.view.active_tab == ActiveTab::Downloads && self.view.offline_filter_active()
                {
                    let len = self.view.offline_list_len();
                    if len > 0 {
                        self.view.offline_filter_selected =
                            (self.view.offline_filter_selected + 1).min(len - 1);
                    }
                    return KeyAction::Continue;
                }
                if self.view.active_tab == ActiveTab::Favorites
                    && self.view.favorites_filter_active()
                {
                    if !self.view.favorites_filtered.is_empty() {
                        self.view.favorites_filter_selected = (self.view.favorites_filter_selected
                            + 1)
                        .min(self.view.favorites_filtered.len() - 1);
                    }
                    return KeyAction::Continue;
                }
                KeyAction::SendCommand(Command::SelectDown)
            }

            // Play selected track or open album detail
            KeyCode::Enter => {
                // Check if the selected item is an album (has album_id but no track)
                let item = match self.view.active_tab {
                    ActiveTab::Search => self.view.search_display.get(self.view.search_selected),
                    ActiveTab::Favorites => self.view.favorites_selected_item(),
                    _ => None,
                };
                if let Some(item) = item {
                    if item.track.is_none() {
                        if let Some(artist_id) = item.artist_id.clone() {
                            self.view.set_nav_overlay(Overlay::ArtistDetail);
                            self.view.artist_detail_selected = 0;
                            self.view.artist_detail_left_scroll = 0;
                            self.view.artist_detail_left_focused = false;
                            return KeyAction::SendCommand(Command::GetArtistDetail { artist_id });
                        }
                        if let Some(album_id) = item.album_id.clone() {
                            self.view
                                .set_nav_overlay(Overlay::AlbumDetail { from_artist: false });
                            self.view.album_detail_selected = 0;
                            self.view.album_detail_left_scroll = 0;
                            self.view.album_detail_left_focused = false;
                            return KeyAction::SendCommand(Command::GetAlbumDetail { album_id });
                        }
                        if let Some(playlist_id) = item.playlist_id.clone() {
                            self.view.reset_playlist_detail_filter();
                            self.view
                                .set_nav_overlay(Overlay::PlaylistDetail { selected: 0 });
                            return KeyAction::SendCommand(Command::GetPlaylistDetail {
                                playlist_id,
                            });
                        }
                        if let Some(show_id) = item.show_id.clone() {
                            // Shows reuse the playlist detail; drop its filter/sort.
                            self.view.reset_playlist_detail_filter();
                            self.view
                                .set_nav_overlay(Overlay::ShowDetail { selected: 0 });
                            return KeyAction::SendCommand(Command::GetShowDetail { show_id });
                        }
                    }
                }
                match self.view.active_tab {
                    ActiveTab::Search => KeyAction::SendCommand(Command::PlayFromSearch {
                        index: self.view.search_selected,
                    }),
                    ActiveTab::Favorites => KeyAction::SendCommand(Command::PlayFromFavorites {
                        index: self.view.favorites_selected_original_index(),
                    }),
                    ActiveTab::Explore => match self.view.explore_category {
                        ExploreCategory::Discovery => self.open_album_detail(),
                        ExploreCategory::Moods => {
                            if self.view.moods.is_empty() {
                                KeyAction::Continue
                            } else {
                                KeyAction::SendCommand(Command::PlayFromMood {
                                    index: self.view.moods_selected,
                                })
                            }
                        }
                        ExploreCategory::Radios => {
                            // Find the original index of the filtered radio in the full list
                            if let Some(filtered_radio) =
                                self.view.radios_filtered.get(self.view.radios_selected)
                            {
                                let original_idx = self
                                    .view
                                    .radios
                                    .iter()
                                    .position(|r| r.id == filtered_radio.id)
                                    .unwrap_or(0);
                                KeyAction::SendCommand(Command::PlayFromRadio {
                                    index: original_idx,
                                })
                            } else {
                                KeyAction::Continue
                            }
                        }
                        ExploreCategory::Categories => {
                            if let Some(genre) =
                                self.view.genres_filtered.get(self.view.genres_selected)
                            {
                                let genre_id = genre.id;
                                let name = genre.name.clone();
                                self.view.set_nav_overlay(Overlay::GenreDetail {
                                    sub_tab: GenreDetailSubTab::default(),
                                    selected: 0,
                                });
                                KeyAction::SendCommand(Command::GetGenreDetail { genre_id, name })
                            } else {
                                KeyAction::Continue
                            }
                        }
                    },
                    ActiveTab::Downloads => match self.view.offline_category {
                        OfflineCategory::Tracks => {
                            KeyAction::SendCommand(Command::PlayFromOffline {
                                index: self.view.offline_selected_track_index(),
                            })
                        }
                        OfflineCategory::Albums | OfflineCategory::Playlists => {
                            self.open_offline_detail()
                        }
                    },
                }
            }

            // Shuffle favorites
            KeyCode::Char('g') => {
                if self.view.active_tab == ActiveTab::Favorites {
                    return KeyAction::SendCommand(Command::ShuffleFavorites);
                }
                KeyAction::Continue
            }

            // Deezer Flow
            KeyCode::Char('f') => KeyAction::SendCommand(Command::StartFlow),

            // Mix inspired by the playing track
            KeyCode::Char('m') => self.start_mix_focused_or_playing(),

            // Like: l the focused track, L the playing one
            KeyCode::Char('l') => self.toggle_like_focused(),
            KeyCode::Char('L') => self.toggle_like_playing(),

            // Player controls
            KeyCode::Char(' ') => KeyAction::SendCommand(Command::TogglePause),
            KeyCode::Char('n') => KeyAction::SendCommand(Command::NextTrack),
            KeyCode::Char('b') => KeyAction::SendCommand(Command::PrevTrack),
            KeyCode::Char('s') => KeyAction::SendCommand(Command::ToggleShuffle),
            KeyCode::Char('r') => KeyAction::SendCommand(Command::CycleRepeat),

            // Volume
            KeyCode::Char('+') | KeyCode::Char('=') => {
                let new_vol = (self.view.volume + 0.05).min(1.0);
                KeyAction::SendCommand(Command::SetVolume { volume: new_vol })
            }
            KeyCode::Char('-') => {
                let new_vol = (self.view.volume - 0.05).max(0.0);
                KeyAction::SendCommand(Command::SetVolume { volume: new_vol })
            }

            // Escape in normal mode: open settings
            KeyCode::Esc => {
                self.view.overlay = Some(Overlay::Settings { selected: 0 });
                KeyAction::Continue
            }

            _ => KeyAction::Continue,
        }
    }

    /// Handle key events when an overlay is open.
    fn handle_overlay_key(&mut self, key: KeyEvent) -> KeyAction {
        let vim_keys = self.view.vim_keys;
        let overlay = self.view.overlay.as_mut().unwrap();
        match overlay {
            Overlay::Help { scroll } => {
                match key.code {
                    KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') => {
                        self.view.pop_overlay();
                    }
                    code if ViewState::nav_down(code, vim_keys) => {
                        *scroll += 1;
                    }
                    code if ViewState::nav_up(code, vim_keys) => {
                        *scroll = scroll.saturating_sub(1);
                    }
                    _ => {}
                }
                KeyAction::Continue
            }
            Overlay::Info { scroll } => {
                // Scrolls the release notes; the draw pass clamps the offset.
                let page = crate::ui::popup::RELEASE_NOTES_HEIGHT as usize;
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter | KeyCode::Char('i') => {
                        self.view.pop_overlay();
                    }
                    code if ViewState::nav_down(code, vim_keys) => *scroll += 1,
                    code if ViewState::nav_up(code, vim_keys) => {
                        *scroll = scroll.saturating_sub(1);
                    }
                    KeyCode::PageDown => *scroll += page,
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(page),
                    KeyCode::Home => *scroll = 0,
                    KeyCode::End => *scroll = usize::MAX,
                    _ => {}
                }
                KeyAction::Continue
            }
            Overlay::Settings { selected } => {
                let family_switchable = self.view.family_switchable;
                let entries = ViewState::settings_entries_for(self.view.snow_season);
                let quit_row = entries.len() - 1;
                let change_profile_row = quit_row + 3;
                let current_entry = entries.get(*selected).copied();
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.view.pop_overlay();
                    }
                    code if ViewState::nav_up(code, vim_keys) => {
                        // Skip the blank line and the "Family account" label.
                        *selected = if *selected == change_profile_row {
                            quit_row
                        } else {
                            selected.saturating_sub(1)
                        };
                    }
                    code if ViewState::nav_down(code, vim_keys) => {
                        *selected = if *selected >= quit_row && family_switchable {
                            change_profile_row
                        } else {
                            (*selected + 1).min(quit_row)
                        };
                    }
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                        if current_entry == Some(SettingsEntry::VimKeys) =>
                    {
                        self.view.vim_keys = !self.view.vim_keys;
                        let _ = Config::update(|c| c.vim_keys = self.view.vim_keys);
                    }
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                        if current_entry == Some(SettingsEntry::Layout) =>
                    {
                        self.toggle_layout_mode();
                    }
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                        if current_entry == Some(SettingsEntry::ChristmasSnow) =>
                    {
                        self.view.christmas_snow = !self.view.christmas_snow;
                        let enabled = self.view.christmas_snow;
                        let _ = Config::update(|c| c.christmas_snow = enabled);
                    }
                    KeyCode::Enter => {
                        if *selected == change_profile_row && family_switchable {
                            self.view.pop_overlay();
                            return KeyAction::SendCommand(Command::SwitchFamilyProfile);
                        }
                        if let Some(entry) = current_entry {
                            match entry {
                                SettingsEntry::Shortcuts => {
                                    self.view.push_overlay(Overlay::Help { scroll: 0 });
                                    return KeyAction::Continue;
                                }
                                SettingsEntry::Themes => {
                                    let current = Theme::current();
                                    let idx = ThemeId::ALL
                                        .iter()
                                        .position(|&t| t == current)
                                        .unwrap_or(0);
                                    self.view
                                        .push_overlay(Overlay::ThemePicker { selected: idx });
                                    return KeyAction::Continue;
                                }
                                SettingsEntry::Quality => {
                                    let current = self.view.quality;
                                    let idx = AudioQuality::ALL
                                        .iter()
                                        .position(|&q| q == current)
                                        .unwrap_or(1);
                                    self.view
                                        .push_overlay(Overlay::QualityPicker { selected: idx });
                                    return KeyAction::Continue;
                                }
                                SettingsEntry::Equalizer => {
                                    self.view.push_overlay(Overlay::Equalizer { column: 1 });
                                    return KeyAction::Continue;
                                }
                                SettingsEntry::Language => {
                                    let current = i18n::current_locale();
                                    let idx =
                                        Locale::ALL.iter().position(|&l| l == current).unwrap_or(0);
                                    self.view
                                        .push_overlay(Overlay::LanguagePicker { selected: idx });
                                    return KeyAction::Continue;
                                }
                                SettingsEntry::VimKeys => {
                                    self.view.vim_keys = !self.view.vim_keys;
                                    let _ = Config::update(|c| c.vim_keys = self.view.vim_keys);
                                    return KeyAction::Continue;
                                }
                                SettingsEntry::Layout => {
                                    self.toggle_layout_mode();
                                    return KeyAction::Continue;
                                }
                                SettingsEntry::ChristmasSnow => {
                                    self.view.christmas_snow = !self.view.christmas_snow;
                                    let enabled = self.view.christmas_snow;
                                    let _ = Config::update(|c| c.christmas_snow = enabled);
                                    return KeyAction::Continue;
                                }
                                SettingsEntry::Logout => {
                                    self.view.pop_overlay();
                                    return KeyAction::SendCommand(Command::Logout);
                                }
                                SettingsEntry::Background => {
                                    return KeyAction::Detach;
                                }
                                SettingsEntry::Quit => {
                                    return KeyAction::Quit;
                                }
                            }
                        }
                    }
                    _ => {}
                }
                // Also close on Ctrl+O
                if key.code == KeyCode::Char('o') && key.modifiers.contains(KeyModifiers::CONTROL) {
                    self.view.pop_overlay();
                }
                KeyAction::Continue
            }
            Overlay::LanguagePicker { selected } => {
                let count = Locale::ALL.len();
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.view.pop_overlay();
                    }
                    code if ViewState::nav_up(code, vim_keys) => {
                        *selected = selected.saturating_sub(1);
                    }
                    code if ViewState::nav_down(code, vim_keys) => {
                        *selected = (*selected + 1).min(count - 1);
                    }
                    KeyCode::Enter => {
                        let locale = Locale::ALL[*selected];
                        i18n::set(locale);
                        let _ = Config::update(|c| c.language = Some(locale.as_str().to_string()));
                        self.view.pop_overlay();
                    }
                    _ => {}
                }
                KeyAction::Continue
            }
            Overlay::Equalizer { column } => {
                let col = *column;
                let mut eq = self.view.equalizer.clone();
                // Gain of the focused column, and a setter writing it back.
                let current = match col.checked_sub(1) {
                    Some(band) => eq.gains[band],
                    None => eq.preamp,
                }
                .round();
                let set = |eq: &mut EqSettings, db: f32| match col.checked_sub(1) {
                    Some(band) => eq.set_gain(band, db),
                    None => eq.set_preamp(db),
                };
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.view.pop_overlay();
                        return KeyAction::Continue;
                    }
                    code if ViewState::nav_left(code, vim_keys) => {
                        *column = col.saturating_sub(1);
                        return KeyAction::Continue;
                    }
                    code if ViewState::nav_right(code, vim_keys) => {
                        *column = (col + 1).min(EQ_BAND_COUNT);
                        return KeyAction::Continue;
                    }
                    code if ViewState::nav_up(code, vim_keys) => {
                        set(&mut eq, current + 1.0);
                        eq.enabled = true;
                    }
                    code if ViewState::nav_down(code, vim_keys) => {
                        set(&mut eq, current - 1.0);
                        eq.enabled = true;
                    }
                    KeyCode::Char('0') => {
                        set(&mut eq, 0.0);
                    }
                    KeyCode::Char(' ') | KeyCode::Enter => {
                        eq.enabled = !eq.enabled;
                    }
                    KeyCode::Char('p') | KeyCode::Char('P') => {
                        let presets = EqPreset::ALL;
                        let n = presets.len();
                        // From `Custom` (not in the list), `p` starts at the first preset.
                        let next = match presets.iter().position(|&p| p == eq.preset) {
                            Some(i) if key.code == KeyCode::Char('P') => (i + n - 1) % n,
                            Some(i) => (i + 1) % n,
                            None => 0,
                        };
                        eq.apply_preset(presets[next]);
                        eq.enabled = true;
                    }
                    // Volume, next/prev, shuffle, repeat, like keep working
                    // (Space stays the EQ on/off toggle above).
                    code => {
                        return self
                            .player_control_action(code)
                            .unwrap_or(KeyAction::Continue)
                    }
                }
                // Optimistic update so the bars move before the daemon's snapshot.
                self.view.equalizer = eq.clone();
                KeyAction::SendCommand(Command::SetEqualizer { settings: eq })
            }
            Overlay::QualityPicker { selected } => {
                let count = AudioQuality::ALL.len();
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.view.pop_overlay();
                    }
                    code if ViewState::nav_up(code, vim_keys) => {
                        *selected = selected.saturating_sub(1);
                    }
                    code if ViewState::nav_down(code, vim_keys) => {
                        *selected = (*selected + 1).min(count - 1);
                    }
                    KeyCode::Enter => {
                        let quality = AudioQuality::ALL[*selected];
                        self.view.pop_overlay();
                        return KeyAction::SendCommand(Command::SetQuality { quality });
                    }
                    _ => {}
                }
                KeyAction::Continue
            }
            Overlay::AlbumDetail { .. } => self.handle_album_detail_key(key),
            Overlay::ArtistDetail => self.handle_artist_detail_key(key),
            Overlay::PlaylistDetail { .. } => self.handle_playlist_detail_key(key),
            Overlay::ShowDetail { .. } => self.handle_show_detail_key(key),
            Overlay::GenreDetail { .. } => self.handle_genre_detail_key(key),
            Overlay::WaitingList { .. } => self.handle_waiting_list_key(key),
            Overlay::OfflineDetail { .. } => self.handle_offline_detail_key(key),
            Overlay::ThemePicker { selected } => {
                let count = ThemeId::ALL.len();
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        // Save transparency then go back to settings
                        let _ = Config::update(|c| c.bg_transparency = Theme::transparency());
                        self.view.pop_overlay();
                    }
                    code if ViewState::nav_up(code, vim_keys) => {
                        *selected = if *selected == 0 {
                            count - 1
                        } else {
                            *selected - 1
                        };
                        Theme::set(ThemeId::ALL[*selected]);
                    }
                    code if ViewState::nav_down(code, vim_keys) => {
                        *selected = (*selected + 1) % count;
                        Theme::set(ThemeId::ALL[*selected]);
                    }
                    KeyCode::Left => {
                        // Transparency is a toggle: knob left = off.
                        Theme::set_transparency(0);
                    }
                    KeyCode::Right => {
                        // Transparency is a toggle: knob right = on.
                        Theme::set_transparency(100);
                    }
                    KeyCode::Enter => {
                        // Confirm selection, save theme + transparency to config, back to settings
                        let theme_id = ThemeId::ALL[*selected];
                        let _ = Config::update(|c| {
                            c.theme = Some(theme_id.as_str().to_string());
                            c.bg_transparency = Theme::transparency();
                        });
                        self.view.pop_overlay();
                    }
                    _ => {}
                }
                KeyAction::Continue
            }
            Overlay::UpdateAvailable {
                version,
                download_url,
                selected,
            } => {
                const UPDATE_OPTIONS: usize = 3;
                match key.code {
                    KeyCode::Esc => {
                        self.view.pop_overlay();
                    }
                    code if ViewState::nav_up(code, vim_keys) => {
                        *selected = selected.saturating_sub(1);
                    }
                    code if ViewState::nav_down(code, vim_keys) => {
                        *selected = (*selected + 1).min(UPDATE_OPTIONS - 1);
                    }
                    KeyCode::Enter => match *selected {
                        0 => {
                            let ver = version.clone();
                            let url = download_url.clone();
                            return KeyAction::PerformUpdate {
                                version: ver,
                                download_url: url,
                            };
                        }
                        1 => {
                            // "Later" — dismiss for this session
                            self.view.pop_overlay();
                        }
                        2 => {
                            // "Never ask again" — persist to config
                            let _ = Config::update(|c| c.skip_update_check = true);
                            self.view.pop_overlay();
                        }
                        _ => {}
                    },
                    _ => {}
                }
                KeyAction::Continue
            }
            Overlay::Updating { .. } => {
                // Ignore all keys while update is in progress
                KeyAction::Continue
            }
            Overlay::CommandPalette { query, selected } => {
                let query_snapshot = query.clone();
                let current_sel = *selected;
                match key.code {
                    KeyCode::Esc => {
                        self.view.pop_overlay();
                        KeyAction::Continue
                    }
                    KeyCode::Up => {
                        *selected = selected.saturating_sub(1);
                        KeyAction::Continue
                    }
                    KeyCode::Char('k') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        *selected = selected.saturating_sub(1);
                        KeyAction::Continue
                    }
                    KeyCode::Down => {
                        let count = palette::filtered_entries(&self.view, &query_snapshot).len();
                        if count > 0 {
                            if let Some(Overlay::CommandPalette { selected, .. }) =
                                self.view.overlay.as_mut()
                            {
                                *selected = (*selected + 1).min(count - 1);
                            }
                        }
                        KeyAction::Continue
                    }
                    KeyCode::Char('j' | 'n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        let count = palette::filtered_entries(&self.view, &query_snapshot).len();
                        if count > 0 {
                            if let Some(Overlay::CommandPalette { selected, .. }) =
                                self.view.overlay.as_mut()
                            {
                                *selected = (*selected + 1).min(count - 1);
                            }
                        }
                        KeyAction::Continue
                    }
                    _ if is_clear_input_key(key) => {
                        query.clear();
                        *selected = 0;
                        KeyAction::Continue
                    }
                    KeyCode::Backspace => {
                        query.pop();
                        *selected = 0;
                        KeyAction::Continue
                    }
                    KeyCode::Char(c)
                        if !key.modifiers.contains(KeyModifiers::CONTROL)
                            && !key.modifiers.contains(KeyModifiers::ALT) =>
                    {
                        query.push(c);
                        *selected = 0;
                        KeyAction::Continue
                    }
                    KeyCode::Enter => {
                        let entries = palette::filtered_entries(&self.view, &query_snapshot);
                        let chosen = entries
                            .get(current_sel.min(entries.len().saturating_sub(1)))
                            .map(|e| e.action.clone());
                        self.view.pop_overlay();
                        match chosen {
                            Some(action) => self.execute_palette_action(action),
                            None => KeyAction::Continue,
                        }
                    }
                    _ => KeyAction::Continue,
                }
            }
        }
    }

    /// Open the full track context menu for the selected track in the current list.
    /// Open the track list of the selected downloaded album/playlist as a modal.
    fn open_offline_detail(&mut self) -> KeyAction {
        let target = match self.view.offline_category {
            OfflineCategory::Playlists => self
                .view
                .offline_selected_playlist()
                .map(|(i, _)| (true, i)),
            _ => self.view.offline_selected_album().map(|(i, _)| (false, i)),
        };
        let Some((playlist, index)) = target else {
            return KeyAction::Continue;
        };
        self.view.offline_detail_filter_input.clear();
        self.view.offline_detail_filter_typing = false;
        self.view.push_overlay(Overlay::OfflineDetail {
            playlist,
            index,
            selected: 0,
        });
        KeyAction::Continue
    }

    /// Optimistically toggle a track's favorite status in the local view and send
    /// the corresponding AddFavorite/RemoveFavorite command to the daemon.
    fn toggle_track_favorite(&mut self, track_id: &str) -> KeyAction {
        let is_fav = self.view.is_track_favorite(track_id);
        if is_fav {
            self.view.favorite_track_ids.retain(|id| id != track_id);
            self.view.favorites.retain(|t| t.track_id != track_id);
            KeyAction::SendCommand(Command::RemoveFavorite {
                track_id: track_id.to_string(),
            })
        } else {
            if !self.view.favorite_track_ids.iter().any(|id| id == track_id) {
                self.view.favorite_track_ids.push(track_id.to_string());
            }
            KeyAction::SendCommand(Command::AddFavorite {
                track_id: track_id.to_string(),
            })
        }
    }

    /// Start a mix inspired by the focused track, or by the playing one when
    /// the cursor is not on a track. The daemon keeps the playing track going
    /// when it is the seed.
    fn start_mix_focused_or_playing(&self) -> KeyAction {
        match self.focused_track().or(self.view.current_track.as_ref()) {
            Some(track) => KeyAction::SendCommand(Command::StartMix {
                track_id: track.track_id.clone(),
            }),
            None => KeyAction::Continue,
        }
    }

    /// Track under the cursor in the open overlay or the main list, if the
    /// focused row is a track.
    fn focused_track(&self) -> Option<&TrackData> {
        let view = &self.view;
        if let Some(ref overlay) = view.overlay {
            return match overlay {
                Overlay::AlbumDetail { .. } => view
                    .album_detail
                    .as_ref()?
                    .tracks
                    .get(view.album_detail_selected),
                Overlay::ArtistDetail if view.artist_detail_sub_tab == ArtistSubTab::TopTracks => {
                    view.artist_detail
                        .as_ref()?
                        .top_tracks
                        .get(view.artist_detail_selected)
                }
                Overlay::PlaylistDetail { selected } => view
                    .playlist_detail_tracks_filtered()
                    .get(*selected)
                    .map(|(_, track)| *track),
                Overlay::GenreDetail { sub_tab, selected }
                    if *sub_tab == GenreDetailSubTab::Tracks =>
                {
                    view.genre_detail.as_ref()?.tracks.get(*selected)
                }
                Overlay::WaitingList { selected } => view.queue.get(*selected),
                _ => None,
            };
        }
        if view.screen != Screen::Main || view.popup.is_some() {
            return None;
        }
        let item = match view.active_tab {
            ActiveTab::Search => view.search_display.get(view.search_selected),
            ActiveTab::Favorites
                if matches!(
                    view.favorites_category,
                    FavoritesCategory::Tracks | FavoritesCategory::RecentlyPlayed
                ) =>
            {
                if view.favorites_filter_active() {
                    view.favorites_filtered
                        .get(view.favorites_filter_selected)
                        .map(|(_, item)| item)
                } else {
                    view.favorites_display.get(view.favorites_selected)
                }
            }
            _ => None,
        }?;
        item.track
            .as_ref()
            .filter(|_| item.kind() == ItemKind::Track)
    }

    /// Toggle the playing track's favorite (`L`, `Ctrl+L`).
    fn toggle_like_playing(&mut self) -> KeyAction {
        match self.view.current_track.as_ref() {
            Some(track) => {
                let track_id = track.track_id.clone();
                self.toggle_track_favorite(&track_id)
            }
            None => KeyAction::Continue,
        }
    }

    /// Toggle the favorite of the album or artist whose page is open
    /// (`Ctrl+L`). Nothing on other views.
    fn toggle_like_open_page(&self) -> KeyAction {
        let cmd = match self.view.overlay {
            Some(Overlay::AlbumDetail { .. }) => self
                .view
                .album_detail
                .as_ref()
                .map(|d| self.album_favorite_cmd(&d.album_id)),
            Some(Overlay::ArtistDetail) => self
                .view
                .artist_detail
                .as_ref()
                .map(|d| self.artist_favorite_cmd(&d.artist_id)),
            _ => None,
        };
        cmd.map_or(KeyAction::Continue, KeyAction::SendCommand)
    }

    /// Add the album to favorites, or remove it if it is one.
    fn album_favorite_cmd(&self, album_id: &str) -> Command {
        let album_id = album_id.to_owned();
        if self.view.is_album_favorite(&album_id) {
            Command::RemoveFavoriteAlbum { album_id }
        } else {
            Command::AddFavoriteAlbum { album_id }
        }
    }

    /// Add the artist to favorites, or remove them if they are one.
    fn artist_favorite_cmd(&self, artist_id: &str) -> Command {
        let artist_id = artist_id.to_owned();
        if self.view.is_artist_favorite(&artist_id) {
            Command::RemoveFavoriteArtist { artist_id }
        } else {
            Command::AddFavoriteArtist { artist_id }
        }
    }

    /// Toggle the focused item's favorite (`l`): a track, or an artist or
    /// album in Favorites. Nothing when no such row is focused.
    fn toggle_like_focused(&mut self) -> KeyAction {
        // 1. If an overlay with tracks is open:
        if let Some(ref overlay) = self.view.overlay {
            match overlay {
                Overlay::AlbumDetail { .. } => {
                    if let Some(ref detail) = self.view.album_detail {
                        if let Some(track) = detail.tracks.get(self.view.album_detail_selected) {
                            let track_id = track.track_id.clone();
                            return self.toggle_track_favorite(&track_id);
                        }
                    }
                }
                Overlay::ArtistDetail => {
                    if self.view.artist_detail_sub_tab == ArtistSubTab::TopTracks {
                        if let Some(ref detail) = self.view.artist_detail {
                            if let Some(track) =
                                detail.top_tracks.get(self.view.artist_detail_selected)
                            {
                                let track_id = track.track_id.clone();
                                return self.toggle_track_favorite(&track_id);
                            }
                        }
                    }
                }
                Overlay::PlaylistDetail { selected } => {
                    let filtered = self.view.playlist_detail_tracks_filtered();
                    if let Some((_, track)) = filtered.get(*selected) {
                        let track_id = track.track_id.clone();
                        drop(filtered);
                        return self.toggle_track_favorite(&track_id);
                    }
                }
                Overlay::GenreDetail { sub_tab, selected } => {
                    if *sub_tab == GenreDetailSubTab::Tracks {
                        if let Some(ref detail) = self.view.genre_detail {
                            if let Some(track) = detail.tracks.get(*selected) {
                                let track_id = track.track_id.clone();
                                return self.toggle_track_favorite(&track_id);
                            }
                        }
                    }
                }
                Overlay::WaitingList { selected } => {
                    if let Some(track) = self.view.queue.get(*selected) {
                        let track_id = track.track_id.clone();
                        return self.toggle_track_favorite(&track_id);
                    }
                }
                _ => {}
            }
        }

        // 2. If on main screen without popup/modal:
        if self.view.screen == Screen::Main
            && self.view.overlay.is_none()
            && self.view.popup.is_none()
        {
            match self.view.active_tab {
                ActiveTab::Search => {
                    // A track row also carries its album and artist ids: go
                    // by the row's kind.
                    let target = self
                        .view
                        .search_display
                        .get(self.view.search_selected)
                        .and_then(|item| match item.kind() {
                            ItemKind::Track => item
                                .track
                                .as_ref()
                                .map(|t| (ItemKind::Track, t.track_id.clone())),
                            ItemKind::Album => {
                                item.album_id.clone().map(|id| (ItemKind::Album, id))
                            }
                            ItemKind::Artist => {
                                item.artist_id.clone().map(|id| (ItemKind::Artist, id))
                            }
                            _ => None,
                        });
                    match target {
                        Some((ItemKind::Track, id)) => return self.toggle_track_favorite(&id),
                        Some((ItemKind::Album, id)) => {
                            return KeyAction::SendCommand(self.album_favorite_cmd(&id))
                        }
                        Some((_, id)) => {
                            return KeyAction::SendCommand(self.artist_favorite_cmd(&id))
                        }
                        None => {}
                    }
                }
                ActiveTab::Favorites => match self.view.favorites_category {
                    FavoritesCategory::Tracks | FavoritesCategory::RecentlyPlayed => {
                        let selected = if self.view.favorites_filter_active() {
                            self.view.favorites_filter_selected
                        } else {
                            self.view.favorites_selected
                        };
                        let items: Vec<_> = if self.view.favorites_filter_active() {
                            self.view
                                .favorites_filtered
                                .iter()
                                .map(|(_, item)| item)
                                .collect()
                        } else {
                            self.view.favorites_display.iter().collect()
                        };
                        if let Some(item) = items.get(selected) {
                            if let Some(ref track) = item.track {
                                if self.view.favorites_category == FavoritesCategory::Tracks {
                                    self.view.popup =
                                        Some(PopupMenu::confirm_remove_favorite(track.clone()));
                                    return KeyAction::Continue;
                                }
                                let track_id = track.track_id.clone();
                                return self.toggle_track_favorite(&track_id);
                            }
                        }
                    }
                    FavoritesCategory::Artists => {
                        if let Some(item) = self
                            .view
                            .favorites_display
                            .get(self.view.favorites_selected)
                        {
                            if let Some(ref artist_id) = item.artist_id {
                                return KeyAction::SendCommand(self.artist_favorite_cmd(artist_id));
                            }
                        }
                    }
                    FavoritesCategory::Albums => {
                        if let Some(item) = self
                            .view
                            .favorites_display
                            .get(self.view.favorites_selected)
                        {
                            if let Some(ref album_id) = item.album_id {
                                return KeyAction::SendCommand(self.album_favorite_cmd(album_id));
                            }
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }

        KeyAction::Continue
    }

    /// Player controls that stay available while a detail overlay is open.
    /// Returns `None` when the key is not a player control, so callers keep
    /// their own fallthrough behaviour.
    ///
    /// Shared by every detail overlay so the set can't drift between them —
    /// `s` and `r` used to be missing from all of them.
    fn player_control_action(&self, key: KeyCode) -> Option<KeyAction> {
        let cmd = match key {
            KeyCode::Char(' ') => Command::TogglePause,
            KeyCode::Char('n') => Command::NextTrack,
            KeyCode::Char('b') => Command::PrevTrack,
            KeyCode::Char('s') => Command::ToggleShuffle,
            KeyCode::Char('r') => Command::CycleRepeat,
            KeyCode::Char('f') => Command::StartFlow,
            KeyCode::Char('m') => return Some(self.start_mix_focused_or_playing()),
            KeyCode::Char('L') => {
                if let Some(ref track) = self.view.current_track {
                    let is_fav = self.view.is_track_favorite(&track.track_id);
                    let cmd = if is_fav {
                        Command::RemoveFavorite {
                            track_id: track.track_id.clone(),
                        }
                    } else {
                        Command::AddFavorite {
                            track_id: track.track_id.clone(),
                        }
                    };
                    return Some(KeyAction::SendCommand(cmd));
                }
                return None;
            }
            KeyCode::Char('+') | KeyCode::Char('=') => Command::SetVolume {
                volume: (self.view.volume + 0.05).min(1.0),
            },
            KeyCode::Char('-') => Command::SetVolume {
                volume: (self.view.volume - 0.05).max(0.0),
            },
            _ => return None,
        };
        Some(KeyAction::SendCommand(cmd))
    }

    /// Handle key events in the offline album/playlist detail modal.
    fn handle_offline_detail_key(&mut self, key: KeyEvent) -> KeyAction {
        let (playlist, index, selected) = match self.view.overlay {
            Some(Overlay::OfflineDetail {
                playlist,
                index,
                selected,
            }) => (playlist, index, selected),
            _ => return KeyAction::Continue,
        };

        // Filter typing mode swallows most keys.
        if self.view.offline_detail_filter_typing {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.view.offline_detail_filter_typing = false,
                _ if is_clear_input_key(key) => {
                    self.view.offline_detail_filter_input.clear();
                    self.set_offline_detail_selected(0);
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.view.offline_detail_filter_input.push(c);
                    self.set_offline_detail_selected(0);
                }
                KeyCode::Backspace => {
                    self.view.offline_detail_filter_input.pop();
                    self.set_offline_detail_selected(0);
                }
                _ => {}
            }
            return KeyAction::Continue;
        }

        let tracks: Vec<(usize, String)> = self
            .view
            .offline_detail_tracks(playlist, index)
            .iter()
            .map(|(i, t)| (*i, t.track_id.clone()))
            .collect();

        match key.code {
            KeyCode::Esc => {
                self.view.offline_detail_filter_input.clear();
                self.view.pop_overlay();
                KeyAction::Continue
            }
            KeyCode::Char('/') => {
                self.view.offline_detail_filter_typing = true;
                self.set_offline_detail_selected(0);
                KeyAction::Continue
            }
            code if self.view.is_nav_up(code) => {
                self.set_offline_detail_selected(selected.saturating_sub(1));
                KeyAction::Continue
            }
            code if self.view.is_nav_down(code) => {
                let max = tracks.len().saturating_sub(1);
                self.set_offline_detail_selected((selected + 1).min(max));
                KeyAction::Continue
            }
            KeyCode::Enter => {
                let Some((track_index, _)) = tracks.get(selected) else {
                    return KeyAction::Continue;
                };
                if playlist {
                    let Some(p) = self.view.offline_playlists.get(index) else {
                        return KeyAction::Continue;
                    };
                    KeyAction::SendCommand(Command::PlayOfflinePlaylist {
                        playlist_id: p.playlist_id.clone(),
                        track_index: *track_index,
                    })
                } else {
                    let Some(a) = self.view.offline_albums.get(index) else {
                        return KeyAction::Continue;
                    };
                    KeyAction::SendCommand(Command::PlayOfflineAlbum {
                        album_id: a.album_id.clone(),
                        track_index: *track_index,
                    })
                }
            }
            KeyCode::Char('x') => {
                if let Some((track_index, _)) = tracks.get(selected) {
                    let track = if playlist {
                        self.view
                            .offline_playlists
                            .get(index)
                            .and_then(|p| p.tracks.get(*track_index))
                    } else {
                        self.view
                            .offline_albums
                            .get(index)
                            .and_then(|a| a.tracks.get(*track_index))
                    };
                    if let Some(track) = track.cloned() {
                        self.view.popup = Some(PopupMenu::remove_offline_only(PopupTarget::Track(
                            Box::new(track),
                        )));
                    }
                }
                KeyAction::Continue
            }
            // Player controls (play/pause, prev/next, shuffle, repeat,
            // volume) stay active while this overlay is open.
            other => self
                .player_control_action(other)
                .unwrap_or(KeyAction::Continue),
        }
    }

    /// Move the cursor of the offline detail modal.
    fn set_offline_detail_selected(&mut self, index: usize) {
        if let Some(Overlay::OfflineDetail { selected, .. }) = self.view.overlay.as_mut() {
            *selected = index;
        }
    }

    fn open_item_popup(&mut self) {
        // Downloads tab: everything listed is already stored locally, so the
        // only action offered is dropping it from offline storage.
        if self.view.active_tab == ActiveTab::Downloads {
            if let Some(target) = self.offline_popup_target() {
                self.view.popup = Some(PopupMenu::remove_offline_only(target));
            }
            return;
        }

        if self.view.active_tab == ActiveTab::Explore
            && self.view.explore_category == ExploreCategory::Discovery
        {
            if let Some(album) = self.view.new_releases.get(self.view.new_releases_selected) {
                let is_fav = self.view.is_album_favorite(&album.album_id);
                self.view.popup = Some(PopupMenu::for_album(
                    album.album_id.clone(),
                    album.title.clone(),
                    album.artist.clone(),
                    is_fav,
                ));
            }
            return;
        }

        // Try to get a DisplayItem from the current tab
        let display_item = match self.view.active_tab {
            ActiveTab::Search => self
                .view
                .search_display
                .get(self.view.search_selected)
                .cloned(),
            ActiveTab::Favorites => self.view.favorites_selected_item().cloned(),
            _ => None,
        };

        // Check if the item is an artist or album (non-track item)
        if let Some(ref item) = display_item {
            if let Some(ref artist_id) = item.artist_id {
                if item.track.is_none() {
                    let is_fav = self.view.is_artist_favorite(artist_id);
                    self.view.popup = Some(PopupMenu::for_artist(
                        artist_id.clone(),
                        item.col1.clone(),
                        is_fav,
                    ));
                    return;
                }
            }
            if let Some(ref album_id) = item.album_id {
                if item.track.is_none() {
                    let is_fav = self.view.is_album_favorite(album_id);
                    self.view.popup = Some(PopupMenu::for_album(
                        album_id.clone(),
                        item.col1.clone(),
                        item.col2.clone(),
                        is_fav,
                    ));
                    return;
                }
            }
            if let Some(ref playlist_id) = item.playlist_id {
                if item.track.is_none() {
                    let nb_songs = item
                        .col3
                        .split_whitespace()
                        .next()
                        .and_then(|n| n.parse::<u64>().ok())
                        .unwrap_or(0);
                    self.view.popup = Some(PopupMenu::for_playlist(
                        playlist_id.clone(),
                        item.col1.clone(),
                        nb_songs,
                    ));
                    return;
                }
            }
        }

        // Fall back to track popup
        let track = match self.view.active_tab {
            ActiveTab::Search | ActiveTab::Favorites => display_item.and_then(|d| d.track),
            _ => None,
        };

        if let Some(track) = track {
            let is_fav = self.view.is_track_favorite(&track.track_id);
            self.view.popup = Some(PopupMenu::full(track, is_fav));
        }
    }

    fn lookup_custom_action(
        &self,
        c: char,
        modifiers: KeyModifiers,
    ) -> Option<(String, deezer_core::config::CustomActionCommand)> {
        if !matches!(c, '1'..='9')
            || modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            || self.view.custom_actions.is_empty()
        {
            return None;
        }
        let key = c.to_string();
        self.view
            .custom_actions
            .get(&key)
            .cloned()
            .map(|cmd| (key, cmd))
    }

    fn run_custom_action(
        &mut self,
        key: String,
        action: deezer_core::config::CustomActionCommand,
        target: crate::custom_actions::ActionTarget,
    ) {
        let label = if target.artist.is_empty() {
            target.title.clone()
        } else {
            format!("{} - {}", target.artist, target.title)
        };
        self.view.toast = Some(Toast::new(
            format!("Action [{key}]: {label}"),
            Duration::from_secs(3),
        ));
        crate::custom_actions::spawn_action(key, action, target, self.custom_action_tx.clone());
    }

    /// Resolve the currently focused item across main tabs, docked queue, and
    /// detail overlays, falling back to the currently playing track.
    fn focused_action_target(&self) -> Option<crate::custom_actions::ActionTarget> {
        use crate::custom_actions::ActionTarget;

        let target = match &self.view.overlay {
            Some(Overlay::AlbumDetail { .. }) => self.view.album_detail.as_ref().map(|detail| {
                if !self.view.album_detail_left_focused {
                    if let Some(track) = detail.tracks.get(self.view.album_detail_selected) {
                        return ActionTarget::track(track);
                    }
                }
                ActionTarget::album(&detail.album_id, &detail.title, &detail.artist)
            }),
            Some(Overlay::PlaylistDetail { selected }) => {
                let filtered = self.view.playlist_detail_tracks_filtered();
                if let Some((_, track)) = filtered.get(*selected) {
                    Some(ActionTarget::track(track))
                } else {
                    self.view
                        .playlist_detail
                        .as_ref()
                        .map(|d| ActionTarget::playlist(&d.playlist_id, &d.title))
                }
            }
            Some(Overlay::ShowDetail { selected }) => {
                self.view.playlist_detail.as_ref().map(|detail| {
                    if let Some(ep) = detail.tracks.get(*selected) {
                        ActionTarget::episode(ep)
                    } else {
                        ActionTarget::podcast(&detail.playlist_id, &detail.title)
                    }
                })
            }
            Some(Overlay::ArtistDetail) => self.view.artist_detail.as_ref().map(|detail| {
                if self.view.artist_detail_left_focused {
                    return ActionTarget::artist(&detail.artist_id, &detail.name);
                }
                let sub_tab = self.view.artist_detail_sub_tab;
                let index = self.view.artist_detail_selected;
                let focused = if sub_tab == ArtistSubTab::TopTracks {
                    detail.top_tracks.get(index).map(ActionTarget::track)
                } else if sub_tab == ArtistSubTab::Similar {
                    detail
                        .similar_artists
                        .get(index)
                        .map(|a| ActionTarget::artist(&a.artist_id, &a.name))
                } else {
                    detail
                        .albums_for_tab(sub_tab)
                        .get(index)
                        .map(|a| ActionTarget::album(&a.album_id, &a.title, &detail.name))
                };
                focused.unwrap_or_else(|| ActionTarget::artist(&detail.artist_id, &detail.name))
            }),
            Some(Overlay::GenreDetail { sub_tab, selected }) => {
                self.view.genre_detail.as_ref().and_then(|detail| match sub_tab {
                    GenreDetailSubTab::Tracks => detail.tracks.get(*selected).map(ActionTarget::track),
                    GenreDetailSubTab::NewReleases => detail
                        .new_releases
                        .get(*selected)
                        .map(|a| ActionTarget::album(&a.album_id, &a.title, &a.artist)),
                    GenreDetailSubTab::Albums => detail
                        .albums
                        .get(*selected)
                        .map(|a| ActionTarget::album(&a.album_id, &a.title, &a.artist)),
                    GenreDetailSubTab::Artists => detail
                        .artists
                        .get(*selected)
                        .map(|a| ActionTarget::artist(&a.artist_id, &a.name)),
                    GenreDetailSubTab::Playlists => detail
                        .playlists
                        .get(*selected)
                        .map(|p| ActionTarget::playlist(&p.playlist_id, &p.title)),
                    GenreDetailSubTab::Radios => None,
                })
            }
            Some(Overlay::WaitingList { selected }) => {
                self.view.queue.get(*selected).map(ActionTarget::track)
            }
            Some(Overlay::OfflineDetail {
                playlist,
                index,
                selected,
            }) => {
                let tracks = self.view.offline_detail_tracks(*playlist, *index);
                if let Some((_, track)) = tracks.get(*selected) {
                    Some(ActionTarget::track(track))
                } else if *playlist {
                    self.view
                        .offline_playlists
                        .get(*index)
                        .map(|p| ActionTarget::playlist(&p.playlist_id, &p.title))
                } else {
                    self.view
                        .offline_albums
                        .get(*index)
                        .map(|a| ActionTarget::album(&a.album_id, &a.title, &a.artist))
                }
            }
            None => {
                if self.view.queue_visible && self.view.queue_focused {
                    self.view
                        .queue
                        .get(self.view.queue_selected)
                        .map(ActionTarget::track)
                } else {
                    match self.view.active_tab {
                        ActiveTab::Search => self
                            .view
                            .search_display
                            .get(self.view.search_selected)
                            .and_then(ActionTarget::from_display_item),
                        ActiveTab::Favorites => self
                            .view
                            .favorites_selected_item()
                            .and_then(ActionTarget::from_display_item),
                        ActiveTab::Explore
                            if self.view.explore_category == ExploreCategory::Discovery =>
                        {
                            self.view
                                .new_releases
                                .get(self.view.new_releases_selected)
                                .map(|a| ActionTarget::album(&a.album_id, &a.title, &a.artist))
                        }
                        ActiveTab::Downloads => self.offline_popup_target().map(|t| match t {
                            PopupTarget::Track(track) => ActionTarget::track(&track),
                            PopupTarget::Album {
                                album_id,
                                title,
                                artist,
                            } => ActionTarget::album(album_id, title, artist),
                            PopupTarget::Playlist {
                                playlist_id, title, ..
                            } => ActionTarget::playlist(playlist_id, title),
                            PopupTarget::Artist { artist_id, name } => {
                                ActionTarget::artist(artist_id, name)
                            }
                        }),
                        _ => None,
                    }
                }
            }
            _ => None,
        };

        target.or_else(|| self.view.current_track.as_ref().map(ActionTarget::track))
    }

    /// What the Downloads tab cursor is pointing at: a stand-alone track, a
    /// downloaded album/playlist, or a track inside one of them.
    fn offline_popup_target(&self) -> Option<PopupTarget> {
        match self.view.offline_category {
            OfflineCategory::Tracks => self
                .view
                .offline_selected_track()
                .map(|ot| PopupTarget::Track(Box::new(ot.track.clone()))),
            OfflineCategory::Albums => {
                let (_, album) = self.view.offline_selected_album()?;
                Some(PopupTarget::Album {
                    album_id: album.album_id.clone(),
                    title: album.title.clone(),
                    artist: album.artist.clone(),
                })
            }
            OfflineCategory::Playlists => {
                let (_, playlist) = self.view.offline_selected_playlist()?;
                Some(PopupTarget::Playlist {
                    playlist_id: playlist.playlist_id.clone(),
                    title: playlist.title.clone(),
                    nb_songs: playlist.nb_tracks,
                })
            }
        }
    }

    /// Handle key events in the album detail overlay.
    fn handle_album_detail_key(&mut self, key: KeyEvent) -> KeyAction {
        // x: context menu for focused track
        if key.code == KeyCode::Char('x') {
            if let Some(ref detail) = self.view.album_detail {
                if let Some(track) = detail.tracks.get(self.view.album_detail_selected).cloned() {
                    let is_fav = self.view.is_track_favorite(&track.track_id);
                    self.view.popup = Some(PopupMenu::full(track, is_fav));
                }
            }
            return KeyAction::Continue;
        }
        // l: toggle favorite for focused track (L, the playing one, is a
        // player control)
        if key.code == KeyCode::Char('l') && !self.view.vim_keys {
            if let Some(ref detail) = self.view.album_detail {
                if let Some(track) = detail.tracks.get(self.view.album_detail_selected) {
                    let track_id = track.track_id.clone();
                    return self.toggle_track_favorite(&track_id);
                }
            }
            return KeyAction::Continue;
        }
        match key.code {
            KeyCode::Esc => {
                self.view.pop_overlay();
                KeyAction::Continue
            }
            code if self.view.is_nav_left(code) => {
                if self.view.album_detail_left_scrollable {
                    self.view.album_detail_left_focused = true;
                }
                KeyAction::Continue
            }
            code if self.view.is_nav_right(code) => {
                self.view.album_detail_left_focused = false;
                KeyAction::Continue
            }
            code if self.view.is_nav_up(code) => {
                if self.view.album_detail_left_focused {
                    self.view.album_detail_left_scroll =
                        self.view.album_detail_left_scroll.saturating_sub(1);
                } else {
                    self.view.album_detail_selected =
                        self.view.album_detail_selected.saturating_sub(1);
                }
                KeyAction::Continue
            }
            code if self.view.is_nav_down(code) => {
                if self.view.album_detail_left_focused {
                    self.view.album_detail_left_scroll =
                        self.view.album_detail_left_scroll.saturating_add(1);
                } else if let Some(ref detail) = self.view.album_detail {
                    if !detail.tracks.is_empty() {
                        self.view.album_detail_selected =
                            (self.view.album_detail_selected + 1).min(detail.tracks.len() - 1);
                    }
                }
                KeyAction::Continue
            }
            KeyCode::Enter => {
                if self.view.album_detail_left_focused {
                    KeyAction::Continue
                } else {
                    let index = self.view.album_detail_selected;
                    KeyAction::SendCommand(Command::PlayFromAlbum { index })
                }
            }
            KeyCode::Char('t') => {
                if let Some(ref detail) = self.view.album_detail {
                    if let Some(track) = detail.tracks.get(self.view.album_detail_selected) {
                        if let Some(ref artist_id) = track.artist_id {
                            let artist_id = artist_id.clone();
                            self.view.push_overlay(Overlay::ArtistDetail);
                            self.view.artist_detail_selected = 0;
                            return KeyAction::SendCommand(Command::GetArtistDetail { artist_id });
                        }
                    }
                }
                KeyAction::Continue
            }
            KeyCode::Char('d') => {
                if let Some(ref detail) = self.view.album_detail {
                    let album_id = detail.album_id.clone();
                    KeyAction::SendCommand(Command::DownloadAlbumOffline { album_id })
                } else {
                    KeyAction::Continue
                }
            }
            // Open waiting list on top of album detail
            KeyCode::Char('w') => {
                self.view.push_overlay(Overlay::WaitingList { selected: 0 });
                KeyAction::Continue
            }
            // Player controls (play/pause, prev/next, shuffle, repeat,
            // volume) stay active while this overlay is open.
            other => self
                .player_control_action(other)
                .unwrap_or(KeyAction::Continue),
        }
    }

    /// Handle key events in the artist detail overlay.
    fn handle_artist_detail_key(&mut self, key: KeyEvent) -> KeyAction {
        // x: context menu for focused track
        if key.code == KeyCode::Char('x') {
            if self.view.artist_detail_sub_tab == ArtistSubTab::TopTracks {
                if let Some(ref detail) = self.view.artist_detail {
                    if let Some(track) = detail
                        .top_tracks
                        .get(self.view.artist_detail_selected)
                        .cloned()
                    {
                        let is_fav = self.view.is_track_favorite(&track.track_id);
                        self.view.popup = Some(PopupMenu::full(track, is_fav));
                    }
                }
            }
            return KeyAction::Continue;
        }
        // l: toggle favorite for the focused track, album or similar artist
        // (L, the playing track, is a player control)
        if key.code == KeyCode::Char('l') && !self.view.vim_keys {
            if self.view.artist_detail_sub_tab == ArtistSubTab::TopTracks {
                if let Some(ref detail) = self.view.artist_detail {
                    if let Some(track) = detail.top_tracks.get(self.view.artist_detail_selected) {
                        let track_id = track.track_id.clone();
                        return self.toggle_track_favorite(&track_id);
                    }
                }
            } else if let Some(ref detail) = self.view.artist_detail {
                let selected = self.view.artist_detail_selected;
                let cmd = match self.view.artist_detail_sub_tab {
                    ArtistSubTab::Similar => detail
                        .similar_artists
                        .get(selected)
                        .map(|a| self.artist_favorite_cmd(&a.artist_id)),
                    tab => detail
                        .albums_for_tab(tab)
                        .get(selected)
                        .map(|a| self.album_favorite_cmd(&a.album_id)),
                };
                if let Some(cmd) = cmd {
                    return KeyAction::SendCommand(cmd);
                }
            }
            return KeyAction::Continue;
        }
        match key.code {
            KeyCode::Esc => {
                self.view.pop_overlay();
                KeyAction::Continue
            }
            // Switch sub-tab with h/l; left panel is a virtual tab before TopTracks
            code if self.view.is_nav_left(code) => {
                if self.view.artist_detail_left_focused {
                    // Already on left panel, nothing to do
                } else if self.view.artist_detail_sub_tab == ArtistSubTab::TopTracks
                    && self.view.artist_detail_left_scrollable
                {
                    // Step into left panel only if it has scrollable content
                    self.view.artist_detail_left_focused = true;
                } else {
                    self.view.artist_detail_sub_tab = self.view.artist_detail_sub_tab.prev();
                    self.view.artist_detail_selected = 0;
                }
                KeyAction::Continue
            }
            code if self.view.is_nav_right(code) => {
                if self.view.artist_detail_left_focused {
                    // Step out of left panel into TopTracks
                    self.view.artist_detail_left_focused = false;
                    self.view.artist_detail_sub_tab = ArtistSubTab::TopTracks;
                    self.view.artist_detail_selected = 0;
                } else {
                    self.view.artist_detail_sub_tab = self.view.artist_detail_sub_tab.next();
                    self.view.artist_detail_selected = 0;
                }
                KeyAction::Continue
            }
            code if self.view.is_nav_up(code) => {
                if self.view.artist_detail_left_focused {
                    self.view.artist_detail_left_scroll =
                        self.view.artist_detail_left_scroll.saturating_sub(1);
                } else {
                    self.view.artist_detail_selected =
                        self.view.artist_detail_selected.saturating_sub(1);
                }
                KeyAction::Continue
            }
            code if self.view.is_nav_down(code) => {
                if self.view.artist_detail_left_focused {
                    self.view.artist_detail_left_scroll =
                        self.view.artist_detail_left_scroll.saturating_add(1);
                } else {
                    let count = self.artist_detail_list_len();
                    if count > 0 {
                        self.view.artist_detail_selected =
                            (self.view.artist_detail_selected + 1).min(count - 1);
                    }
                }
                KeyAction::Continue
            }
            KeyCode::Enter => {
                let sub_tab = self.view.artist_detail_sub_tab;
                let index = self.view.artist_detail_selected;
                if sub_tab == ArtistSubTab::TopTracks {
                    KeyAction::SendCommand(Command::PlayFromArtist { index })
                } else if sub_tab == ArtistSubTab::Similar {
                    // Open the artist detail for the selected similar artist
                    if let Some(ref detail) = self.view.artist_detail {
                        if let Some(artist) = detail.similar_artists.get(index) {
                            let artist_id = artist.artist_id.clone();
                            self.view.set_nav_overlay(Overlay::ArtistDetail);
                            self.view.artist_detail_selected = 0;
                            self.view.artist_detail_sub_tab = ArtistSubTab::TopTracks;
                            self.view.artist_detail_left_scroll = 0;
                            self.view.artist_detail_left_focused = false;
                            return KeyAction::SendCommand(Command::GetArtistDetail { artist_id });
                        }
                    }
                    KeyAction::Continue
                } else {
                    // Open the album detail for the selected album entry
                    if let Some(ref detail) = self.view.artist_detail {
                        let albums = detail.albums_for_tab(sub_tab);
                        if let Some(album) = albums.get(index) {
                            let album_id = album.album_id.clone();
                            self.view
                                .push_overlay(Overlay::AlbumDetail { from_artist: false });
                            self.view.album_detail_selected = 0;
                            return KeyAction::SendCommand(Command::GetAlbumDetail { album_id });
                        }
                    }
                    KeyAction::Continue
                }
            }
            // Open waiting list on top of artist detail
            KeyCode::Char('w') => {
                self.view.push_overlay(Overlay::WaitingList { selected: 0 });
                KeyAction::Continue
            }
            // Player controls (play/pause, prev/next, shuffle, repeat,
            // volume) stay active while this overlay is open.
            other => self
                .player_control_action(other)
                .unwrap_or(KeyAction::Continue),
        }
    }

    /// Get the number of items in the current artist detail sub-tab list.
    fn artist_detail_list_len(&self) -> usize {
        if let Some(ref detail) = self.view.artist_detail {
            match self.view.artist_detail_sub_tab {
                ArtistSubTab::TopTracks => detail.top_tracks.len(),
                ArtistSubTab::Similar => detail.similar_artists.len(),
                other => detail.albums_for_tab(other).len(),
            }
        } else {
            0
        }
    }

    /// Open the album detail overlay for the selected item.
    fn open_album_detail(&mut self) -> KeyAction {
        let album_id = match self.view.active_tab {
            ActiveTab::Explore if self.view.explore_category == ExploreCategory::Discovery => self
                .view
                .new_releases
                .get(self.view.new_releases_selected)
                .map(|album| &album.album_id),
            tab => {
                let item = match tab {
                    ActiveTab::Search => self.view.search_display.get(self.view.search_selected),
                    ActiveTab::Favorites => self.view.favorites_selected_item(),
                    _ => None,
                };
                item.and_then(|item| {
                    item.album_id.as_ref().or_else(|| {
                        item.track
                            .as_ref()
                            .and_then(|track| track.album_id.as_ref())
                    })
                })
            }
        };
        let Some(album_id) = album_id.cloned() else {
            return KeyAction::Continue;
        };
        self.view
            .set_nav_overlay(Overlay::AlbumDetail { from_artist: false });
        self.view.album_detail_selected = 0;
        self.view.album_detail_left_scroll = 0;
        self.view.album_detail_left_focused = false;
        KeyAction::SendCommand(Command::GetAlbumDetail { album_id })
    }

    /// Open artist detail page for the currently selected item.
    fn open_artist_detail(&mut self) -> KeyAction {
        let item = match self.view.active_tab {
            ActiveTab::Search => self.view.search_display.get(self.view.search_selected),
            ActiveTab::Favorites => self.view.favorites_selected_item(),
            _ => None,
        };

        // Try artist_id directly from the DisplayItem (artist search/favorites)
        if let Some(artist_id) = item.and_then(|i| i.artist_id.clone()) {
            self.view.set_nav_overlay(Overlay::ArtistDetail);
            self.view.artist_detail_selected = 0;
            return KeyAction::SendCommand(Command::GetArtistDetail { artist_id });
        }

        // For tracks, get artist_id from the embedded TrackData
        if let Some(artist_id) = item
            .and_then(|i| i.track.as_ref())
            .and_then(|t| t.artist_id.clone())
        {
            self.view.set_nav_overlay(Overlay::ArtistDetail);
            self.view.artist_detail_selected = 0;
            return KeyAction::SendCommand(Command::GetArtistDetail { artist_id });
        }

        KeyAction::Continue
    }

    /// Handle key events in the playlist detail overlay.
    fn handle_playlist_detail_key(&mut self, key: KeyEvent) -> KeyAction {
        let selected = match self.view.overlay {
            Some(Overlay::PlaylistDetail { selected }) => selected,
            _ => return KeyAction::Continue,
        };

        // Filter typing mode swallows most keys (title/artist search via `/`).
        if self.view.playlist_detail_filter_typing {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => self.view.playlist_detail_filter_typing = false,
                _ if is_clear_input_key(key) => {
                    self.view.playlist_detail_filter_input.clear();
                    self.set_playlist_detail_selected(0);
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.view.playlist_detail_filter_input.push(c);
                    self.set_playlist_detail_selected(0);
                }
                KeyCode::Backspace => {
                    self.view.playlist_detail_filter_input.pop();
                    self.set_playlist_detail_selected(0);
                }
                _ => {}
            }
            return KeyAction::Continue;
        }

        // The cursor addresses the filtered view; resolve it to the track's real
        // index in the playlist (and a clone of that one track) up front, so the
        // borrow is released before mutating the view below.
        let filtered = self.view.playlist_detail_tracks_filtered();
        let filtered_len = filtered.len();
        let focused: Option<(usize, TrackData)> =
            filtered.get(selected).map(|(i, t)| (*i, (*t).clone()));
        drop(filtered);

        // x: context menu for focused track
        if key.code == KeyCode::Char('x') {
            if let (Some((_, track)), Some(playlist_id)) = (
                focused.as_ref(),
                self.view
                    .playlist_detail
                    .as_ref()
                    .map(|d| d.playlist_id.clone()),
            ) {
                let is_fav = self.view.is_track_favorite(&track.track_id);
                self.view.popup = Some(PopupMenu::full_in_playlist(
                    track.clone(),
                    is_fav,
                    playlist_id,
                ));
            }
            return KeyAction::Continue;
        }

        // l: toggle favorite for focused track (L, the playing one, is a
        // player control)
        if key.code == KeyCode::Char('l') && !self.view.vim_keys {
            if let Some((_, track)) = focused.as_ref() {
                let track_id = track.track_id.clone();
                return self.toggle_track_favorite(&track_id);
            }
            return KeyAction::Continue;
        }

        match key.code {
            KeyCode::Esc => {
                self.view.playlist_detail_filter_input.clear();
                self.view.pop_overlay();
                KeyAction::Continue
            }
            KeyCode::Char('/') => {
                self.view.playlist_detail_filter_typing = true;
                self.set_playlist_detail_selected(0);
                KeyAction::Continue
            }
            code if self.view.is_nav_up(code) => {
                let new_sel = selected.saturating_sub(1);
                self.view.overlay = Some(Overlay::PlaylistDetail { selected: new_sel });
                KeyAction::Continue
            }
            code if self.view.is_nav_down(code) => {
                let max = filtered_len.saturating_sub(1);
                let new_sel = (selected + 1).min(max);
                self.view.overlay = Some(Overlay::PlaylistDetail { selected: new_sel });
                KeyAction::Continue
            }
            // Cycle the sort order. The cursor and the scroll stay on the same
            // row: only the tracks under them change.
            KeyCode::Char('o') => {
                self.view.playlist_detail_sort = self.view.playlist_detail_sort.next();
                KeyAction::Continue
            }
            KeyCode::Enter => match focused {
                Some((track_index, _)) => {
                    KeyAction::SendCommand(self.view.play_from_playlist(track_index))
                }
                None => KeyAction::Continue,
            },
            // Download the whole playlist for offline mode (same as `d` on an album)
            KeyCode::Char('d') => {
                if let Some(ref detail) = self.view.playlist_detail {
                    KeyAction::SendCommand(Command::DownloadPlaylistOffline {
                        playlist_id: detail.playlist_id.clone(),
                    })
                } else {
                    KeyAction::Continue
                }
            }
            // Open waiting list on top of playlist detail
            KeyCode::Char('w') => {
                self.view.push_overlay(Overlay::WaitingList { selected: 0 });
                KeyAction::Continue
            }
            // Player controls (play/pause, prev/next, shuffle, repeat,
            // volume) stay active while this overlay is open.
            other => self
                .player_control_action(other)
                .unwrap_or(KeyAction::Continue),
        }
    }

    /// Move the cursor of the playlist detail modal.
    fn set_playlist_detail_selected(&mut self, index: usize) {
        if let Some(Overlay::PlaylistDetail { selected }) = self.view.overlay.as_mut() {
            *selected = index;
        }
    }

    /// Handle key events in the podcast show overlay. Same navigation as the
    /// playlist detail, without the playlist-only actions (`x`, `d`).
    fn handle_show_detail_key(&mut self, key: KeyEvent) -> KeyAction {
        let selected = match self.view.overlay {
            Some(Overlay::ShowDetail { selected }) => selected,
            _ => return KeyAction::Continue,
        };

        let episode_count = self
            .view
            .playlist_detail
            .as_ref()
            .map(|d| d.tracks.len())
            .unwrap_or(0);

        match key.code {
            KeyCode::Esc => {
                self.view.pop_overlay();
                KeyAction::Continue
            }
            code if self.view.is_nav_up(code) => {
                let new_sel = selected.saturating_sub(1);
                self.view.overlay = Some(Overlay::ShowDetail { selected: new_sel });
                KeyAction::Continue
            }
            code if self.view.is_nav_down(code) => {
                let max = episode_count.saturating_sub(1);
                let new_sel = (selected + 1).min(max);
                self.view.overlay = Some(Overlay::ShowDetail { selected: new_sel });
                KeyAction::Continue
            }
            KeyCode::Enter => KeyAction::SendCommand(Command::PlayFromPlaylist {
                index: selected,
                order: Vec::new(),
            }),
            // Open waiting list on top of the show
            KeyCode::Char('w') => {
                self.view.push_overlay(Overlay::WaitingList { selected: 0 });
                KeyAction::Continue
            }
            // Player controls (play/pause, prev/next, shuffle, repeat,
            // volume) stay active while this overlay is open.
            other => self
                .player_control_action(other)
                .unwrap_or(KeyAction::Continue),
        }
    }

    /// Handle key events in the genre/category detail overlay.
    fn handle_genre_detail_key(&mut self, key: KeyEvent) -> KeyAction {
        let (sub_tab, selected) = match self.view.overlay {
            Some(Overlay::GenreDetail { sub_tab, selected }) => (sub_tab, selected),
            _ => return KeyAction::Continue,
        };

        let count = self
            .view
            .genre_detail
            .as_ref()
            .map(|d| match sub_tab {
                GenreDetailSubTab::Tracks => d.tracks.len(),
                GenreDetailSubTab::NewReleases => d.new_releases.len(),
                GenreDetailSubTab::Albums => d.albums.len(),
                GenreDetailSubTab::Artists => d.artists.len(),
                GenreDetailSubTab::Playlists => d.playlists.len(),
                GenreDetailSubTab::Radios => d.radios.len(),
            })
            .unwrap_or(0);

        // l: toggle favorite for the focused track, album or artist (L, the
        // playing track, is a player control)
        if key.code == KeyCode::Char('l') && !self.view.vim_keys {
            let Some(ref detail) = self.view.genre_detail else {
                return KeyAction::Continue;
            };
            let cmd = match sub_tab {
                GenreDetailSubTab::Tracks => {
                    if let Some(track) = detail.tracks.get(selected) {
                        let track_id = track.track_id.clone();
                        return self.toggle_track_favorite(&track_id);
                    }
                    None
                }
                GenreDetailSubTab::NewReleases => detail
                    .new_releases
                    .get(selected)
                    .map(|a| self.album_favorite_cmd(&a.album_id)),
                GenreDetailSubTab::Albums => detail
                    .albums
                    .get(selected)
                    .map(|a| self.album_favorite_cmd(&a.album_id)),
                GenreDetailSubTab::Artists => detail
                    .artists
                    .get(selected)
                    .map(|a| self.artist_favorite_cmd(&a.artist_id)),
                GenreDetailSubTab::Playlists | GenreDetailSubTab::Radios => None,
            };
            return cmd.map_or(KeyAction::Continue, KeyAction::SendCommand);
        }

        match key.code {
            KeyCode::Esc => {
                self.view.pop_overlay();
                KeyAction::Continue
            }
            code if self.view.is_nav_left(code) => {
                self.view.overlay = Some(Overlay::GenreDetail {
                    sub_tab: sub_tab.prev(),
                    selected: 0,
                });
                KeyAction::Continue
            }
            code if self.view.is_nav_right(code) => {
                self.view.overlay = Some(Overlay::GenreDetail {
                    sub_tab: sub_tab.next(),
                    selected: 0,
                });
                KeyAction::Continue
            }
            code if self.view.is_nav_up(code) => {
                let new_sel = selected.saturating_sub(1);
                self.view.overlay = Some(Overlay::GenreDetail {
                    sub_tab,
                    selected: new_sel,
                });
                KeyAction::Continue
            }
            code if self.view.is_nav_down(code) => {
                let max = count.saturating_sub(1);
                let new_sel = (selected + 1).min(max);
                self.view.overlay = Some(Overlay::GenreDetail {
                    sub_tab,
                    selected: new_sel,
                });
                KeyAction::Continue
            }
            KeyCode::Enter => {
                let Some(detail) = self.view.genre_detail.as_ref() else {
                    return KeyAction::Continue;
                };
                match sub_tab {
                    GenreDetailSubTab::Tracks => {
                        if selected < detail.tracks.len() {
                            KeyAction::SendCommand(Command::PlayFromGenreTrack { index: selected })
                        } else {
                            KeyAction::Continue
                        }
                    }
                    GenreDetailSubTab::NewReleases | GenreDetailSubTab::Albums => {
                        let albums = if sub_tab == GenreDetailSubTab::NewReleases {
                            &detail.new_releases
                        } else {
                            &detail.albums
                        };
                        if let Some(album) = albums.get(selected) {
                            let album_id = album.album_id.clone();
                            self.view
                                .push_overlay(Overlay::AlbumDetail { from_artist: false });
                            self.view.album_detail_selected = 0;
                            self.view.album_detail_left_scroll = 0;
                            self.view.album_detail_left_focused = false;
                            KeyAction::SendCommand(Command::GetAlbumDetail { album_id })
                        } else {
                            KeyAction::Continue
                        }
                    }
                    GenreDetailSubTab::Artists => {
                        if let Some(artist) = detail.artists.get(selected) {
                            let artist_id = artist.artist_id.clone();
                            self.view.push_overlay(Overlay::ArtistDetail);
                            self.view.artist_detail_selected = 0;
                            self.view.artist_detail_left_scroll = 0;
                            self.view.artist_detail_left_focused = false;
                            KeyAction::SendCommand(Command::GetArtistDetail { artist_id })
                        } else {
                            KeyAction::Continue
                        }
                    }
                    GenreDetailSubTab::Playlists => {
                        if let Some(playlist) = detail.playlists.get(selected) {
                            let playlist_id = playlist.playlist_id.clone();
                            self.view.reset_playlist_detail_filter();
                            self.view
                                .push_overlay(Overlay::PlaylistDetail { selected: 0 });
                            KeyAction::SendCommand(Command::GetPlaylistDetail { playlist_id })
                        } else {
                            KeyAction::Continue
                        }
                    }
                    GenreDetailSubTab::Radios => {
                        if selected < detail.radios.len() {
                            KeyAction::SendCommand(Command::PlayFromGenreRadio { index: selected })
                        } else {
                            KeyAction::Continue
                        }
                    }
                }
            }
            // Player controls (play/pause, prev/next, shuffle, repeat,
            // volume) stay active while this overlay is open.
            other => self
                .player_control_action(other)
                .unwrap_or(KeyAction::Continue),
        }
    }

    /// Handle key events in the waiting list overlay.
    fn handle_waiting_list_key(&mut self, key: KeyEvent) -> KeyAction {
        let selected = match self.view.overlay {
            Some(Overlay::WaitingList { selected }) => selected,
            _ => return KeyAction::Continue,
        };

        // x: context menu for focused track
        if key.code == KeyCode::Char('x') {
            if let Some(track) = self.view.queue.get(selected).cloned() {
                let is_fav = self.view.is_track_favorite(&track.track_id);
                self.view.popup = Some(PopupMenu::full(track, is_fav));
            }
            return KeyAction::Continue;
        }

        match key.code {
            KeyCode::Enter => {
                if selected < self.view.queue.len() {
                    KeyAction::SendCommand(Command::PlayFromQueue { index: selected })
                } else {
                    KeyAction::Continue
                }
            }
            KeyCode::Esc | KeyCode::Char('w') => {
                self.view.pop_overlay();
                KeyAction::Continue
            }
            code if self.view.is_nav_up(code) => {
                let new_sel = selected.saturating_sub(1);
                self.view.overlay = Some(Overlay::WaitingList { selected: new_sel });
                KeyAction::Continue
            }
            code if self.view.is_nav_down(code) => {
                let max = self.view.queue.len().saturating_sub(1);
                let new_sel = (selected + 1).min(max);
                self.view.overlay = Some(Overlay::WaitingList { selected: new_sel });
                KeyAction::Continue
            }
            // Remove from queue (delete/backspace)
            KeyCode::Delete | KeyCode::Char('d') => {
                // Can't remove the currently playing track
                if selected != self.view.queue_index && selected < self.view.queue.len() {
                    let action =
                        KeyAction::SendCommand(Command::RemoveFromQueue { index: selected });
                    // Adjust selection if needed
                    let new_sel = if selected >= self.view.queue.len().saturating_sub(1) {
                        selected.saturating_sub(1)
                    } else {
                        selected
                    };
                    self.view.overlay = Some(Overlay::WaitingList { selected: new_sel });
                    return action;
                }
                KeyAction::Continue
            }
            // Toggle favorite
            KeyCode::Char('l') if !self.view.vim_keys => {
                if let Some(track) = self.view.queue.get(selected) {
                    let track_id = track.track_id.clone();
                    return self.toggle_track_favorite(&track_id);
                }
                KeyAction::Continue
            }
            // Player controls (play/pause, prev/next, shuffle, repeat,
            // volume) stay active while this overlay is open.
            other => self
                .player_control_action(other)
                .unwrap_or(KeyAction::Continue),
        }
    }

    /// Handle key events when a popup menu is open.
    fn handle_popup_key(&mut self, key: KeyEvent) -> KeyAction {
        let vim_keys = self.view.vim_keys;
        let popup = self.view.popup.as_mut().unwrap();

        // Pre-extract track_id for playlist picker (avoids borrow conflict)
        let track_id_for_playlist = popup.track().map(|t| t.track_id.clone());

        // Handle playlist picker sub-menu
        if let Some(ref mut sub) = popup.sub_menu {
            match sub {
                SubMenu::PlaylistPicker {
                    playlists,
                    selected,
                    loading,
                    filter_input,
                    filter_typing,
                } => {
                    if *loading {
                        if key.code == KeyCode::Esc {
                            popup.sub_menu = None;
                        }
                        return KeyAction::Continue;
                    }

                    // Playlists matching the current fuzzy filter (indices into `playlists`).
                    let filtered: Vec<usize> = if filter_input.is_empty() {
                        (0..playlists.len()).collect()
                    } else {
                        let query = filter_input.to_lowercase();
                        playlists
                            .iter()
                            .enumerate()
                            .filter(|(_, pl)| fuzzy_match(&query, &pl.title.to_lowercase()))
                            .map(|(i, _)| i)
                            .collect()
                    };
                    // Index 0 = "+ Create new playlist" entry; 1..=N = filtered playlists.
                    let total = filtered.len() + 1;

                    if *filter_typing {
                        match key.code {
                            KeyCode::Esc | KeyCode::Enter => {
                                *filter_typing = false;
                                return KeyAction::Continue;
                            }
                            _ if is_clear_input_key(key) => {
                                filter_input.clear();
                                *selected = (*selected).min(total.saturating_sub(1));
                                return KeyAction::Continue;
                            }
                            KeyCode::Char(c)
                                if !key.modifiers.contains(KeyModifiers::CONTROL)
                                    && !key.modifiers.contains(KeyModifiers::ALT) =>
                            {
                                filter_input.push(c);
                                *selected = (*selected).min(total.saturating_sub(1));
                                return KeyAction::Continue;
                            }
                            KeyCode::Backspace => {
                                filter_input.pop();
                                *selected = (*selected).min(total.saturating_sub(1));
                                return KeyAction::Continue;
                            }
                            _ => return KeyAction::Continue,
                        }
                    }

                    match key.code {
                        KeyCode::Esc => {
                            popup.sub_menu = None;
                            return KeyAction::Continue;
                        }
                        KeyCode::Char('/') => {
                            *filter_typing = true;
                            return KeyAction::Continue;
                        }
                        code if ViewState::nav_up(code, vim_keys) => {
                            *selected = selected.saturating_sub(1);
                            return KeyAction::Continue;
                        }
                        code if ViewState::nav_down(code, vim_keys) => {
                            *selected = (*selected + 1).min(total.saturating_sub(1));
                            return KeyAction::Continue;
                        }
                        KeyCode::Enter => {
                            if *selected == 0 {
                                popup.sub_menu = Some(SubMenu::CreatePlaylistInput {
                                    name: String::new(),
                                    cursor: 0,
                                });
                                return KeyAction::Continue;
                            }
                            if let Some(&idx) = filtered.get(*selected - 1) {
                                if let Some(pl) = playlists.get(idx) {
                                    if let Some(ref track_id) = track_id_for_playlist {
                                        let cmd = Command::AddToPlaylist {
                                            playlist_id: pl.playlist_id.clone(),
                                            track_id: track_id.clone(),
                                        };
                                        self.view.popup = None;
                                        return KeyAction::SendCommand(cmd);
                                    }
                                }
                            }
                            return KeyAction::Continue;
                        }
                        _ => return KeyAction::Continue,
                    }
                }
                SubMenu::TrackInfo => {
                    if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                        self.view.popup = None;
                    }
                    return KeyAction::Continue;
                }
                SubMenu::CreatePlaylistInput { name, cursor } => match key.code {
                    KeyCode::Esc => {
                        // Back to picker
                        let playlists = self.view.playlists.clone();
                        if let Some(ref mut popup) = self.view.popup {
                            popup.sub_menu = Some(SubMenu::PlaylistPicker {
                                playlists,
                                selected: 0,
                                loading: false,
                                filter_input: String::new(),
                                filter_typing: false,
                            });
                        }
                        return KeyAction::Continue;
                    }
                    KeyCode::Enter => {
                        let title = name.trim().to_string();
                        if title.is_empty() {
                            return KeyAction::Continue;
                        }
                        let Some(track_id) = track_id_for_playlist else {
                            return KeyAction::Continue;
                        };
                        self.view.popup = None;
                        return KeyAction::SendCommand(Command::CreatePlaylistAndAdd {
                            title,
                            track_id,
                        });
                    }
                    KeyCode::Backspace => {
                        if *cursor > 0 {
                            let mut chars: Vec<char> = name.chars().collect();
                            chars.remove(*cursor - 1);
                            *name = chars.into_iter().collect();
                            *cursor -= 1;
                        }
                        return KeyAction::Continue;
                    }
                    KeyCode::Left => {
                        *cursor = cursor.saturating_sub(1);
                        return KeyAction::Continue;
                    }
                    KeyCode::Right => {
                        *cursor = (*cursor + 1).min(name.chars().count());
                        return KeyAction::Continue;
                    }
                    KeyCode::Char(c) => {
                        let mut chars: Vec<char> = name.chars().collect();
                        chars.insert(*cursor, c);
                        *name = chars.into_iter().collect();
                        *cursor += 1;
                        return KeyAction::Continue;
                    }
                    _ => return KeyAction::Continue,
                },
                SubMenu::RenamePlaylistInput { name, cursor } => match key.code {
                    KeyCode::Esc => {
                        popup.sub_menu = None;
                        return KeyAction::Continue;
                    }
                    KeyCode::Enter => {
                        let new_title = name.trim().to_string();
                        if new_title.is_empty() {
                            return KeyAction::Continue;
                        }
                        let playlist_id = match &popup.target {
                            PopupTarget::Playlist { playlist_id, .. } => playlist_id.clone(),
                            _ => return KeyAction::Continue,
                        };
                        self.view.popup = None;
                        return KeyAction::SendCommand(Command::RenamePlaylist {
                            playlist_id,
                            new_title,
                        });
                    }
                    KeyCode::Backspace => {
                        if *cursor > 0 {
                            let mut chars: Vec<char> = name.chars().collect();
                            chars.remove(*cursor - 1);
                            *name = chars.into_iter().collect();
                            *cursor -= 1;
                        }
                        return KeyAction::Continue;
                    }
                    KeyCode::Left => {
                        *cursor = cursor.saturating_sub(1);
                        return KeyAction::Continue;
                    }
                    KeyCode::Right => {
                        *cursor = (*cursor + 1).min(name.chars().count());
                        return KeyAction::Continue;
                    }
                    KeyCode::Char(c) => {
                        let mut chars: Vec<char> = name.chars().collect();
                        chars.insert(*cursor, c);
                        *name = chars.into_iter().collect();
                        *cursor += 1;
                        return KeyAction::Continue;
                    }
                    _ => return KeyAction::Continue,
                },
                SubMenu::ConfirmDeletePlaylist { confirm_yes } => match key.code {
                    KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                        popup.sub_menu = None;
                        return KeyAction::Continue;
                    }
                    KeyCode::Char('y') | KeyCode::Char('Y') => {
                        let playlist_id = match &popup.target {
                            PopupTarget::Playlist { playlist_id, .. } => playlist_id.clone(),
                            _ => return KeyAction::Continue,
                        };
                        self.view.popup = None;
                        return KeyAction::SendCommand(Command::DeletePlaylist { playlist_id });
                    }
                    KeyCode::Tab
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Char('h')
                    | KeyCode::Char('l')
                        if matches!(key.code, KeyCode::Tab | KeyCode::Left | KeyCode::Right)
                            || vim_keys =>
                    {
                        *confirm_yes = !*confirm_yes;
                        return KeyAction::Continue;
                    }
                    KeyCode::Enter => {
                        if *confirm_yes {
                            let playlist_id = match &popup.target {
                                PopupTarget::Playlist { playlist_id, .. } => playlist_id.clone(),
                                _ => return KeyAction::Continue,
                            };
                            self.view.popup = None;
                            return KeyAction::SendCommand(Command::DeletePlaylist { playlist_id });
                        } else {
                            popup.sub_menu = None;
                            return KeyAction::Continue;
                        }
                    }
                    _ => return KeyAction::Continue,
                },
                SubMenu::ConfirmRemoveFavorite { confirm_yes } => match key.code {
                    KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                        self.view.popup = None;
                        return KeyAction::Continue;
                    }
                    KeyCode::Char('y') | KeyCode::Char('Y') => {
                        let track_id = match &popup.target {
                            PopupTarget::Track(track) => track.track_id.clone(),
                            _ => return KeyAction::Continue,
                        };
                        self.view.popup = None;
                        return KeyAction::SendCommand(Command::RemoveFavorite { track_id });
                    }
                    KeyCode::Tab
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Char('h')
                    | KeyCode::Char('l')
                        if matches!(key.code, KeyCode::Tab | KeyCode::Left | KeyCode::Right)
                            || vim_keys =>
                    {
                        *confirm_yes = !*confirm_yes;
                        return KeyAction::Continue;
                    }
                    KeyCode::Enter => {
                        if *confirm_yes {
                            let track_id = match &popup.target {
                                PopupTarget::Track(track) => track.track_id.clone(),
                                _ => return KeyAction::Continue,
                            };
                            self.view.popup = None;
                            return KeyAction::SendCommand(Command::RemoveFavorite { track_id });
                        } else {
                            self.view.popup = None;
                            return KeyAction::Continue;
                        }
                    }
                    _ => return KeyAction::Continue,
                },
            }
        }

        // Main popup menu navigation
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.view.popup = None;
                KeyAction::Continue
            }
            code if ViewState::nav_up(code, vim_keys) => {
                popup.select_prev();
                KeyAction::Continue
            }
            code if ViewState::nav_down(code, vim_keys) => {
                popup.select_next();
                KeyAction::Continue
            }
            KeyCode::Enter => {
                let action = popup.items[popup.selected].action.clone();
                self.execute_popup_action(action)
            }
            _ => KeyAction::Continue,
        }
    }

    /// Execute a popup menu action.
    fn execute_popup_action(&mut self, action: PopupAction) -> KeyAction {
        let popup = self.view.popup.as_ref().unwrap();
        let target = popup.target.clone();
        let is_favorite = popup.is_favorite;

        match action {
            PopupAction::Header => KeyAction::Continue,
            PopupAction::ToggleFavorite => {
                if let PopupTarget::Track(track) = target {
                    let cmd = if is_favorite {
                        Command::RemoveFavorite {
                            track_id: track.track_id,
                        }
                    } else {
                        Command::AddFavorite {
                            track_id: track.track_id,
                        }
                    };
                    self.view.popup = None;
                    KeyAction::SendCommand(cmd)
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::ToggleFavoriteArtist => {
                if let PopupTarget::Artist { artist_id, .. } = target {
                    let cmd = if is_favorite {
                        Command::RemoveFavoriteArtist { artist_id }
                    } else {
                        Command::AddFavoriteArtist { artist_id }
                    };
                    self.view.popup = None;
                    KeyAction::SendCommand(cmd)
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::ToggleFavoriteAlbum => {
                if let PopupTarget::Album { album_id, .. } = target {
                    let cmd = if is_favorite {
                        Command::RemoveFavoriteAlbum { album_id }
                    } else {
                        Command::AddFavoriteAlbum { album_id }
                    };
                    self.view.popup = None;
                    KeyAction::SendCommand(cmd)
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::AddToPlaylist => {
                // Open playlist picker sub-menu
                if self.view.playlists.is_empty() {
                    // Request playlists from daemon and show loading
                    if let Some(ref mut popup) = self.view.popup {
                        popup.sub_menu = Some(SubMenu::PlaylistPicker {
                            playlists: Vec::new(),
                            selected: 0,
                            loading: true,
                            filter_input: String::new(),
                            filter_typing: false,
                        });
                    }
                    KeyAction::SendCommand(Command::RequestPlaylists)
                } else {
                    // Playlists already loaded
                    let playlists = self.view.playlists.clone();
                    if let Some(ref mut popup) = self.view.popup {
                        popup.sub_menu = Some(SubMenu::PlaylistPicker {
                            playlists,
                            selected: 0,
                            loading: false,
                            filter_input: String::new(),
                            filter_typing: false,
                        });
                    }
                    KeyAction::Continue
                }
            }
            PopupAction::DownloadOffline => {
                if let PopupTarget::Track(track) = target {
                    self.view.popup = None;
                    KeyAction::SendCommand(Command::DownloadOffline { track: *track })
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::DownloadContainerOffline => {
                self.view.popup = None;
                match target {
                    PopupTarget::Playlist { playlist_id, .. } => {
                        KeyAction::SendCommand(Command::DownloadPlaylistOffline { playlist_id })
                    }
                    PopupTarget::Album { album_id, .. } => {
                        KeyAction::SendCommand(Command::DownloadAlbumOffline { album_id })
                    }
                    _ => KeyAction::Continue,
                }
            }
            PopupAction::RemoveOffline => {
                self.view.popup = None;
                match target {
                    PopupTarget::Track(track) => {
                        KeyAction::SendCommand(Command::RemoveOfflineTrack {
                            track_id: track.track_id,
                        })
                    }
                    PopupTarget::Album { album_id, .. } => {
                        KeyAction::SendCommand(Command::RemoveOfflineAlbum { album_id })
                    }
                    PopupTarget::Playlist { playlist_id, .. } => {
                        KeyAction::SendCommand(Command::RemoveOfflinePlaylist { playlist_id })
                    }
                    PopupTarget::Artist { .. } => KeyAction::Continue,
                }
            }
            PopupAction::DislikeTrack => {
                if let PopupTarget::Track(track) = target {
                    self.view.popup = None;
                    KeyAction::SendCommand(Command::DislikeTrack {
                        track_id: track.track_id,
                    })
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::PlayNext => {
                if let PopupTarget::Track(track) = target {
                    self.view.popup = None;
                    KeyAction::SendCommand(Command::PlayNext { track: *track })
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::AddToQueue => {
                if let PopupTarget::Track(track) = target {
                    self.view.popup = None;
                    KeyAction::SendCommand(Command::AddToQueue { track: *track })
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::MixFromTrack => {
                if let PopupTarget::Track(track) = target {
                    self.view.popup = None;
                    KeyAction::SendCommand(Command::StartMix {
                        track_id: track.track_id,
                    })
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::Share => {
                let url = match &target {
                    PopupTarget::Track(track) => {
                        format!("https://www.deezer.com/track/{}", track.track_id)
                    }
                    PopupTarget::Artist { artist_id, .. } => {
                        format!("https://www.deezer.com/artist/{artist_id}")
                    }
                    PopupTarget::Album { album_id, .. } => {
                        format!("https://www.deezer.com/album/{album_id}")
                    }
                    PopupTarget::Playlist { playlist_id, .. } => {
                        format!("https://www.deezer.com/playlist/{playlist_id}")
                    }
                };
                match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(&url)) {
                    Ok(()) => {
                        self.view.toast =
                            Some(Toast::new(t().link_copied.into(), Duration::from_secs(2)));
                    }
                    Err(e) => {
                        self.view.toast = Some(Toast::new(
                            format!("Clipboard error: {e}"),
                            Duration::from_secs(3),
                        ));
                    }
                }
                self.view.popup = None;
                KeyAction::Continue
            }
            PopupAction::TrackInfo => {
                if let Some(ref mut popup) = self.view.popup {
                    popup.sub_menu = Some(SubMenu::TrackInfo);
                }
                KeyAction::Continue
            }
            PopupAction::ViewAlbum => {
                let album_id = match &target {
                    PopupTarget::Track(track) => track.album_id.clone(),
                    PopupTarget::Album { album_id, .. } => Some(album_id.clone()),
                    _ => None,
                };
                if let Some(album_id) = album_id {
                    self.view.popup = None;
                    self.view
                        .push_overlay(Overlay::AlbumDetail { from_artist: false });
                    self.view.album_detail_selected = 0;
                    KeyAction::SendCommand(Command::GetAlbumDetail { album_id })
                } else {
                    self.view.popup = None;
                    self.view.toast =
                        Some(Toast::new(t().no_album_info.into(), Duration::from_secs(2)));
                    KeyAction::Continue
                }
            }
            PopupAction::ViewArtist => {
                let artist_id = match &target {
                    PopupTarget::Track(track) => track.artist_id.clone(),
                    PopupTarget::Artist { artist_id, .. } => Some(artist_id.clone()),
                    _ => None,
                };
                if let Some(artist_id) = artist_id {
                    self.view.popup = None;
                    self.view.push_overlay(Overlay::ArtistDetail);
                    self.view.artist_detail_selected = 0;
                    KeyAction::SendCommand(Command::GetArtistDetail { artist_id })
                } else {
                    self.view.popup = None;
                    KeyAction::Continue
                }
            }
            PopupAction::RemoveFromPlaylist => {
                let popup = self.view.popup.as_ref().unwrap();
                let playlist_id = popup.playlist_context.clone();
                if let (PopupTarget::Track(track), Some(playlist_id)) = (target, playlist_id) {
                    self.view.popup = None;
                    KeyAction::SendCommand(Command::RemoveFromPlaylist {
                        playlist_id,
                        track_id: track.track_id,
                    })
                } else {
                    KeyAction::Continue
                }
            }
            PopupAction::RenamePlaylist => {
                if let PopupTarget::Playlist { ref title, .. } = target {
                    let prefill = title.clone();
                    let cursor = prefill.chars().count();
                    if let Some(ref mut popup) = self.view.popup {
                        popup.sub_menu = Some(SubMenu::RenamePlaylistInput {
                            name: prefill,
                            cursor,
                        });
                    }
                }
                KeyAction::Continue
            }
            PopupAction::DeletePlaylist => {
                if let PopupTarget::Playlist {
                    playlist_id,
                    nb_songs,
                    ..
                } = target
                {
                    if nb_songs == 0 {
                        self.view.popup = None;
                        KeyAction::SendCommand(Command::DeletePlaylist { playlist_id })
                    } else {
                        if let Some(ref mut popup) = self.view.popup {
                            popup.sub_menu =
                                Some(SubMenu::ConfirmDeletePlaylist { confirm_yes: false });
                        }
                        KeyAction::Continue
                    }
                } else {
                    KeyAction::Continue
                }
            }
        }
    }

    /// Route a mouse event. The wheel reuses the arrow-key handlers, so it
    /// scrolls whatever list or panel has focus — except over a detail page's
    /// left column, which scrolls under the cursor whether focused or not.
    fn handle_mouse(&mut self, mouse: MouseEvent) -> KeyAction {
        let (col, row) = (mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.handle_left_click(col, row),
            MouseEventKind::Down(MouseButton::Right) => self.handle_right_click(col, row),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = mouse.kind == MouseEventKind::ScrollUp;
                if self.scroll_detail_left_panel(col, row, up) {
                    return KeyAction::Continue;
                }
                // A text input swallows the arrow keys, so let the wheel take
                // the focus out of it and move the list instead.
                self.view.blur_inputs();
                self.handle_key(KeyEvent::from(if up { KeyCode::Up } else { KeyCode::Down }))
            }
            _ => KeyAction::Continue,
        }
    }

    /// Scroll the album / artist detail left column when the wheel turns over
    /// it. Returns false when the cursor is elsewhere.
    fn scroll_detail_left_panel(&mut self, col: u16, row: u16, up: bool) -> bool {
        let over_panel = matches!(
            self.view.click.borrow().hit(col, row),
            Some(ClickTarget::DetailLeftPanel)
        );
        if !over_panel {
            return false;
        }
        let step = |scroll: u16| {
            if up {
                scroll.saturating_sub(1)
            } else {
                scroll.saturating_add(1)
            }
        };
        // The draw pass clamps the scroll to the panel's content height.
        match self.view.overlay {
            Some(Overlay::AlbumDetail { .. }) => {
                self.view.album_detail_left_scroll = step(self.view.album_detail_left_scroll);
            }
            Some(Overlay::ArtistDetail) => {
                self.view.artist_detail_left_scroll = step(self.view.artist_detail_left_scroll);
            }
            _ => return false,
        }
        true
    }

    /// Hit-test a left click against the widgets the last draw pass recorded.
    /// A second click on the same row within [`DOUBLE_CLICK`] acts as `Enter`.
    fn handle_left_click(&mut self, col: u16, row: u16) -> KeyAction {
        if self.view.screen == Screen::Login {
            // Family profile picker: a click connects to the profile, like a
            // menu option.
            if let Some((rows, offset)) = self.view.login_profile_rows.get() {
                if contains(rows, col, row) {
                    let index = offset + usize::from(row - rows.y);
                    if index < self.view.family_profiles.len() && !self.view.login_loading {
                        self.view.family_profile_selected = index;
                        return handle_family_profile_key(
                            &mut self.view,
                            KeyEvent::from(KeyCode::Enter),
                        );
                    }
                }
                return KeyAction::Continue;
            }
            let on_button = self.view.login_button_area.get().is_some_and(|rect| {
                col >= rect.x && col < rect.right() && row >= rect.y && row < rect.bottom()
            });
            if on_button && self.view.login_mode == LoginMode::Button && !self.view.login_loading {
                return KeyAction::WebLogin;
            }
            return KeyAction::Continue;
        }

        let double = self.last_click.is_some_and(|(c, r, at)| {
            r == row && c.abs_diff(col) <= 2 && at.elapsed() < DOUBLE_CLICK
        });
        self.last_click = Some((col, row, Instant::now()));

        let (target, rows, modal) = {
            let click = self.view.click.borrow();
            (click.hit(col, row), click.rows, click.modal)
        };

        match modal {
            // Clicking the dimmed backdrop closes the modal on top.
            Some(modal) if !contains(modal, col, row) => {
                return self.handle_key(KeyEvent::from(KeyCode::Esc))
            }
            // A modal that records no outline (an update in progress) is inert.
            None if self.view.popup.is_some() || self.view.has_modal_overlay() => {
                return KeyAction::Continue
            }
            _ => {}
        }

        // Clicking anywhere but a text input takes the focus out of it, so the
        // click (and the Enter a double click sends) reaches the list, not the
        // input that was being typed in.
        if !matches!(
            target,
            Some(ClickTarget::FilterInput | ClickTarget::PlaylistFilterInput)
        ) {
            self.view.blur_inputs();
        }

        if let Some(target) = target {
            return self.activate_click_target(target);
        }

        let Some((rows, index)) = rows.and_then(|rows| Some((rows, rows.index_at(col, row)?)))
        else {
            return KeyAction::Continue;
        };
        // A modal's options act on a single click, like any menu.
        if rows.kind == RowsKind::Modal {
            return self.click_modal_row(index);
        }
        if rows.kind == RowsKind::Tab {
            self.view.sidebar_focused = false;
            self.view.queue_focused = false;
        }
        let select = self.select_row(rows.kind, index);
        if !double {
            return select.map_or(KeyAction::Continue, KeyAction::SendCommand);
        }
        // Double click: select, then act on the row as Enter would.
        let action = self.handle_key(KeyEvent::from(KeyCode::Enter));
        with_selection(select, action)
    }

    /// Activate the clicked option of the open modal. The cursor is walked there
    /// with the same keys the keyboard uses, so per-modal side effects (the
    /// theme picker's live preview, for one) still run.
    fn click_modal_row(&mut self, index: usize) -> KeyAction {
        // Section titles inside a context menu are not selectable.
        if let Some(popup) = &self.view.popup {
            if popup.sub_menu.is_none() && popup.items.get(index).is_some_and(|i| i.is_header) {
                return KeyAction::Continue;
            }
        } else if matches!(self.view.overlay, Some(Overlay::Settings { .. }))
            && (self.view.settings_quit_row() + 1..self.view.settings_change_profile_row())
                .contains(&index)
        {
            // Blank line and "Family account" label in Settings.
            return KeyAction::Continue;
        }
        self.walk_modal_cursor(index);
        self.handle_key(KeyEvent::from(KeyCode::Enter))
    }

    /// Walk the open modal's cursor towards `index` with the arrow keys. Stops
    /// at an end of the list, or once it steps over `index` (a section title
    /// the cursor skips).
    fn walk_modal_cursor(&mut self, index: usize) {
        let Some(start) = self.modal_selection() else {
            return;
        };
        let down = start < index;
        let key = KeyEvent::from(if down { KeyCode::Down } else { KeyCode::Up });
        let mut current = start;
        for _ in 0..MAX_MODAL_OPTIONS {
            if current == index || (current < index) != down {
                break;
            }
            self.handle_key(key);
            match self.modal_selection() {
                // The cursor hit an end of the list: stop rather than spin.
                Some(next) if next != current => current = next,
                _ => break,
            }
        }
    }

    /// Home / End / PageUp / PageDown on the topmost list drawn last frame:
    /// first row, last row, or one screenful up / down. `None` when no list
    /// was drawn, so the key can go to the open modal instead.
    fn execute_palette_action(&mut self, action: PaletteAction) -> KeyAction {
        match action {
            PaletteAction::Navigate(item) => {
                self.view.clear_overlays();
                self.activate_sidebar_item(item)
            }
            PaletteAction::OpenPlaylist { playlist_id } => {
                self.view.reset_playlist_detail_filter();
                self.view
                    .set_nav_overlay(Overlay::PlaylistDetail { selected: 0 });
                KeyAction::SendCommand(Command::GetPlaylistDetail { playlist_id })
            }
            PaletteAction::StartFlow => KeyAction::SendCommand(Command::StartFlow),
            PaletteAction::OpenQueue => self.toggle_waiting_list(),
            PaletteAction::OpenEqualizer => {
                self.view.push_overlay(Overlay::Equalizer { column: 1 });
                KeyAction::Continue
            }
            PaletteAction::OpenThemes => {
                let current = Theme::current();
                let idx = ThemeId::ALL.iter().position(|&t| t == current).unwrap_or(0);
                self.view
                    .push_overlay(Overlay::ThemePicker { selected: idx });
                KeyAction::Continue
            }
            PaletteAction::OpenSettings => {
                self.view.push_overlay(Overlay::Settings { selected: 0 });
                KeyAction::Continue
            }
            PaletteAction::OpenHelp => {
                self.view.push_overlay(Overlay::Help { scroll: 0 });
                KeyAction::Continue
            }
            PaletteAction::ToggleSidebar => {
                if self.view.layout_mode.is_modern() {
                    self.toggle_sidebar_or_drawer();
                }
                KeyAction::Continue
            }
        }
    }

    fn toggle_waiting_list(&mut self) -> KeyAction {
        if self.view.layout_mode.is_modern()
            && self.view.overlay.is_none()
            && self.view.last_frame_width >= queue_panel::QUEUE_MIN_TERMINAL_WIDTH
        {
            self.view.queue_docked = !self.view.queue_docked;
            if self.view.queue_docked {
                self.view.queue_selected = self
                    .view
                    .queue_index
                    .min(self.view.queue.len().saturating_sub(1));
            } else {
                self.view.queue_focused = false;
            }
        } else {
            self.view.push_overlay(Overlay::WaitingList { selected: 0 });
        }
        KeyAction::Continue
    }

    fn focus_modern_sidebar(&mut self) {
        self.view.sync_sidebar_selection();
        if !self.view.sidebar_visible {
            self.view.sidebar_drawer_open = true;
        }
        self.view.sidebar_focused = true;
    }

    fn toggle_sidebar_or_drawer(&mut self) {
        if self.view.sidebar_drawer_open {
            self.view.sidebar_drawer_open = false;
            self.view.sidebar_focused = false;
        } else if self.view.last_frame_width >= crate::ui::sidebar::SIDEBAR_MIN_TERMINAL_WIDTH {
            self.view.sidebar_collapsed = !self.view.sidebar_collapsed;
            if self.view.sidebar_collapsed {
                self.view.sidebar_focused = false;
            }
        } else {
            self.view.sync_sidebar_selection();
            self.view.sidebar_drawer_open = true;
            self.view.sidebar_focused = true;
        }
    }

    fn toggle_layout_mode(&mut self) {
        self.view.layout_mode = self.view.layout_mode.toggle();
        if !self.view.layout_mode.is_modern() {
            self.view.sidebar_focused = false;
            self.view.sidebar_drawer_open = false;
            self.view.queue_focused = false;
            self.view.queue_docked = false;
        }
        let mode = self.view.layout_mode;
        let _ = Config::update(|c| c.layout = Some(mode.as_str().to_string()));
    }

    /// Build the daemon command(s) needed to switch to `item` without changing
    /// sidebar focus (used for live navigation in the docked sidebar).
    fn sidebar_item_action(&self, item: SidebarItem) -> KeyAction {
        let (tab, category) = item.to_tab_and_category();
        if self.view.is_offline && tab != ActiveTab::Downloads {
            return KeyAction::Continue;
        }
        let mut cmds = Vec::with_capacity(2);
        if self.view.active_tab != tab {
            cmds.push(Command::SetTab { tab });
        }
        if let Some(index) = category {
            cmds.push(Command::SetCategory { index });
        }
        match cmds.len() {
            0 => KeyAction::Continue,
            1 => KeyAction::SendCommand(cmds.pop().unwrap()),
            _ => KeyAction::MultiCommand(cmds),
        }
    }

    /// Navigate to a sidebar item in Modern layout and return focus to the
    /// content pane.
    fn activate_sidebar_item(&mut self, item: SidebarItem) -> KeyAction {
        self.view.sidebar_focused = false;
        self.view.sidebar_drawer_open = false;
        if item == SidebarItem::Search
            && self.view.search_display.is_empty()
            && !self.view.search_loading
            && !self.view.is_offline
        {
            self.view.input_mode = InputMode::Typing;
        }
        self.sidebar_item_action(item)
    }

    fn jump_in_list(&mut self, code: KeyCode) -> Option<KeyAction> {
        if self.view.queue_visible
            && self.view.queue_focused
            && self.view.overlay.is_none()
            && self.view.popup.is_none()
        {
            let len = self.view.queue.len();
            if len > 0 {
                self.view.queue_selected = jump_target(code, self.view.queue_selected, len, 10);
            }
            return Some(KeyAction::Continue);
        }
        if (self.view.sidebar_visible || self.view.sidebar_drawer_open)
            && self.view.sidebar_focused
            && self.view.overlay.is_none()
            && self.view.popup.is_none()
        {
            let items = SidebarItem::all(self.view.is_offline);
            let prev = self.view.sidebar_selected;
            if !items.is_empty() {
                self.view.sidebar_selected =
                    jump_target(code, self.view.sidebar_selected, items.len(), 10);
            }
            if !self.view.sidebar_drawer_open && self.view.sidebar_selected != prev {
                if let Some(&item) = items.get(self.view.sidebar_selected) {
                    return Some(self.sidebar_item_action(item));
                }
            }
            return Some(KeyAction::Continue);
        }
        let rows = self.view.click.borrow().rows?;
        // A focused album / artist description scrolls with the arrows; there
        // is no row cursor to move.
        let left_panel_focused = match rows.kind {
            RowsKind::AlbumDetail => self.view.album_detail_left_focused,
            RowsKind::ArtistDetail => self.view.artist_detail_left_focused,
            _ => false,
        };
        if rows.len == 0 || left_panel_focused {
            return Some(KeyAction::Continue);
        }
        let Some(current) = self.row_selection(rows.kind) else {
            return Some(KeyAction::Continue);
        };
        let target = jump_target(code, current, rows.len, rows.area.height as usize);
        if rows.kind == RowsKind::Modal {
            self.walk_modal_cursor(target);
            return Some(KeyAction::Continue);
        }
        Some(match self.select_row(rows.kind, target) {
            Some(cmd) => KeyAction::SendCommand(cmd),
            None => KeyAction::Continue,
        })
    }

    /// Cursor position of the list `kind` — the read side of `select_row`.
    fn row_selection(&self, kind: RowsKind) -> Option<usize> {
        let view = &self.view;
        let selected = match kind {
            RowsKind::Tab => match view.active_tab {
                ActiveTab::Search => view.search_selected,
                ActiveTab::Favorites if view.favorites_filter_active() => {
                    view.favorites_filter_selected
                }
                ActiveTab::Favorites => view.favorites_selected,
                ActiveTab::Explore => match view.explore_category {
                    ExploreCategory::Moods => view.moods_selected,
                    ExploreCategory::Categories => view.genres_selected,
                    ExploreCategory::Radios => view.radios_selected,
                    ExploreCategory::Discovery => view.new_releases_selected,
                },
                ActiveTab::Downloads if view.offline_filter_active() => {
                    view.offline_filter_selected
                }
                ActiveTab::Downloads => view.offline_selected,
            },
            RowsKind::AlbumDetail => view.album_detail_selected,
            RowsKind::ArtistDetail => view.artist_detail_selected,
            RowsKind::GenreDetail => match view.overlay {
                Some(Overlay::GenreDetail { selected, .. }) => selected,
                _ => return None,
            },
            RowsKind::PlaylistDetail => match view.overlay {
                Some(Overlay::PlaylistDetail { selected })
                | Some(Overlay::ShowDetail { selected }) => selected,
                _ => return None,
            },
            RowsKind::WaitingList => match view.overlay {
                Some(Overlay::WaitingList { selected }) => selected,
                _ => return None,
            },
            RowsKind::OfflineDetail => match view.overlay {
                Some(Overlay::OfflineDetail { selected, .. }) => selected,
                _ => return None,
            },
            RowsKind::Modal => return self.modal_selection(),
        };
        Some(selected)
    }

    /// Cursor position within the open modal's option list.
    fn modal_selection(&self) -> Option<usize> {
        if let Some(popup) = &self.view.popup {
            return match &popup.sub_menu {
                Some(SubMenu::PlaylistPicker { selected, .. }) => Some(*selected),
                Some(_) => None,
                None => Some(popup.selected),
            };
        }
        match self.view.overlay {
            Some(Overlay::Settings { selected })
            | Some(Overlay::ThemePicker { selected })
            | Some(Overlay::LanguagePicker { selected })
            | Some(Overlay::QualityPicker { selected })
            | Some(Overlay::UpdateAvailable { selected, .. })
            | Some(Overlay::CommandPalette { selected, .. }) => Some(selected),
            _ => None,
        }
    }

    /// Right click opens the context menu of whatever sits under the cursor: the
    /// playing track when clicked in the player bar, otherwise the clicked row.
    fn handle_right_click(&mut self, col: u16, row: u16) -> KeyAction {
        if self.view.screen != Screen::Main
            || self.view.popup.is_some()
            || self.view.has_modal_overlay()
        {
            return KeyAction::Continue;
        }

        let (target, rows) = {
            let click = self.view.click.borrow();
            (click.hit(col, row), click.rows)
        };

        if let Some(target) = target {
            // Same as Ctrl+Space: manage menu for the playing track.
            if matches!(target, ClickTarget::CurrentTrack) {
                self.view.blur_inputs();
                return self.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL));
            }
            return KeyAction::Continue;
        }

        let Some((rows, index)) = rows.and_then(|rows| Some((rows, rows.index_at(col, row)?)))
        else {
            return KeyAction::Continue;
        };
        // Select the row, then open its menu as `x` would.
        let select = self.select_row(rows.kind, index);
        let action = self.handle_key(KeyEvent::from(KeyCode::Char('x')));
        with_selection(select, action)
    }

    /// Perform the action of a clicked widget (tab, category chip, button…).
    fn activate_click_target(&mut self, target: ClickTarget) -> KeyAction {
        match target {
            // Offline mode shows a single tab — there is nothing to switch to.
            ClickTarget::Tab(_) if self.view.is_offline => KeyAction::Continue,
            ClickTarget::Tab(tab) => {
                if tab == ActiveTab::Search
                    && self.view.search_display.is_empty()
                    && !self.view.search_loading
                {
                    self.view.input_mode = InputMode::Typing;
                }
                KeyAction::SendCommand(Command::SetTab { tab })
            }
            ClickTarget::Category(index) => KeyAction::SendCommand(Command::SetCategory { index }),
            ClickTarget::SidebarItem(item) => self.activate_sidebar_item(item),
            ClickTarget::ToggleSidebar => {
                if self.view.layout_mode.is_modern() {
                    self.toggle_sidebar_or_drawer();
                }
                KeyAction::Continue
            }
            ClickTarget::QueueRow(index) => {
                self.view.sidebar_focused = false;
                let already_selected = self.view.queue_focused && self.view.queue_selected == index;
                self.view.queue_focused = true;
                self.view.queue_selected = index;
                if already_selected && index < self.view.queue.len() {
                    KeyAction::SendCommand(Command::PlayFromQueue { index })
                } else {
                    KeyAction::Continue
                }
            }
            ClickTarget::ToggleQueuePanel => {
                self.view.queue_docked = false;
                self.view.queue_focused = false;
                KeyAction::Continue
            }
            ClickTarget::ArtistSubTab(index) => {
                if let Some(&sub_tab) = ArtistSubTab::ALL.get(index) {
                    self.view.artist_detail_sub_tab = sub_tab;
                    self.view.artist_detail_selected = 0;
                    self.view.artist_detail_left_focused = false;
                }
                KeyAction::Continue
            }
            ClickTarget::GenreSubTab(index) => {
                if let (Some(&new_tab), Some(Overlay::GenreDetail { sub_tab, selected })) = (
                    GenreDetailSubTab::ALL.get(index),
                    self.view.overlay.as_mut(),
                ) {
                    *sub_tab = new_tab;
                    *selected = 0;
                }
                KeyAction::Continue
            }
            ClickTarget::FilterInput => {
                self.view.focus_filter_input();
                KeyAction::Continue
            }
            ClickTarget::FlowChip => KeyAction::SendCommand(Command::StartFlow),
            ClickTarget::MixChip => self.start_mix_focused_or_playing(),
            ClickTarget::ToggleLikeCurrentTrack => {
                if let Some(ref track) = self.view.current_track {
                    let track_id = track.track_id.clone();
                    self.toggle_track_favorite(&track_id)
                } else {
                    KeyAction::Continue
                }
            }
            ClickTarget::ShuffleFavorites => KeyAction::SendCommand(Command::ShuffleFavorites),
            // Player bar: right click only.
            ClickTarget::CurrentTrack => KeyAction::Continue,
            ClickTarget::Back => self.handle_key(KeyEvent::from(KeyCode::Esc)),
            // Focus the left column, as `h` does — only when it has something to
            // scroll, otherwise focus there means nothing.
            ClickTarget::DetailLeftPanel => {
                match self.view.overlay {
                    Some(Overlay::AlbumDetail { .. }) => {
                        self.view.album_detail_left_focused =
                            self.view.album_detail_left_scrollable;
                    }
                    Some(Overlay::ArtistDetail) => {
                        self.view.artist_detail_left_focused =
                            self.view.artist_detail_left_scrollable;
                    }
                    _ => {}
                }
                KeyAction::Continue
            }
            ClickTarget::PlaylistFilterInput => {
                if let Some(SubMenu::PlaylistPicker { filter_typing, .. }) = self
                    .view
                    .popup
                    .as_mut()
                    .and_then(|popup| popup.sub_menu.as_mut())
                {
                    *filter_typing = true;
                }
                KeyAction::Continue
            }
            // Left/Right flip the switch; aim at the side that changes it.
            ClickTarget::TransparencyToggle => {
                let key = if Theme::is_transparent() {
                    KeyCode::Left
                } else {
                    KeyCode::Right
                };
                self.handle_key(KeyEvent::from(key))
            }
            ClickTarget::ConfirmChoice(yes) => {
                self.handle_key(KeyEvent::from(KeyCode::Char(if yes { 'y' } else { 'n' })))
            }
        }
    }

    /// Move a list's cursor to a clicked row. Returns the command that syncs the
    /// daemon's cursor, for the lists the daemon owns.
    fn select_row(&mut self, kind: RowsKind, index: usize) -> Option<Command> {
        match kind {
            RowsKind::Tab => match self.view.active_tab {
                ActiveTab::Search => {
                    self.view.search_selected = index;
                    Some(Command::SelectIndex { index })
                }
                ActiveTab::Favorites => {
                    if self.view.favorites_filter_active() {
                        self.view.favorites_filter_selected = index;
                        return None;
                    }
                    self.view.favorites_selected = index;
                    Some(Command::SelectIndex { index })
                }
                ActiveTab::Explore => {
                    match self.view.explore_category {
                        ExploreCategory::Moods => self.view.moods_selected = index,
                        ExploreCategory::Categories => self.view.genres_selected = index,
                        ExploreCategory::Radios => self.view.radios_selected = index,
                        ExploreCategory::Discovery => {
                            self.view.new_releases_selected = index;
                            return Some(Command::SelectIndex { index });
                        }
                    }
                    None
                }
                ActiveTab::Downloads => {
                    if self.view.offline_filter_active() {
                        self.view.offline_filter_selected = index;
                        return None;
                    }
                    self.view.offline_selected = index;
                    Some(Command::SelectIndex { index })
                }
            },
            RowsKind::AlbumDetail => {
                self.view.album_detail_left_focused = false;
                self.view.album_detail_selected = index;
                None
            }
            RowsKind::ArtistDetail => {
                self.view.artist_detail_left_focused = false;
                self.view.artist_detail_selected = index;
                None
            }
            RowsKind::GenreDetail => {
                if let Some(Overlay::GenreDetail { selected, .. }) = self.view.overlay.as_mut() {
                    *selected = index;
                }
                None
            }
            RowsKind::PlaylistDetail => {
                match self.view.overlay.as_mut() {
                    Some(Overlay::PlaylistDetail { selected })
                    | Some(Overlay::ShowDetail { selected }) => *selected = index,
                    _ => {}
                }
                None
            }
            RowsKind::WaitingList => {
                if let Some(Overlay::WaitingList { selected }) = self.view.overlay.as_mut() {
                    *selected = index;
                }
                None
            }
            RowsKind::OfflineDetail => {
                if let Some(Overlay::OfflineDetail { selected, .. }) = self.view.overlay.as_mut() {
                    *selected = index;
                }
                None
            }
            // Handled by `click_modal_row`, which walks the modal's own cursor.
            RowsKind::Modal => None,
        }
    }
}

/// Row a Home / End / PageUp / PageDown key lands on in a list of `len` rows
/// (`len > 0`), `page` of them visible, from the cursor at `current`.
fn jump_target(code: KeyCode, current: usize, len: usize, page: usize) -> usize {
    let page = page.max(1);
    let last = len - 1;
    match code {
        KeyCode::Home => 0,
        KeyCode::End => last,
        KeyCode::PageUp => current.saturating_sub(page).min(last),
        KeyCode::PageDown => (current + page).min(last),
        _ => current.min(last),
    }
}

/// Combine the command that syncs a clicked row's selection with the action the
/// synthesized key produced, so both reach the daemon in order.
fn with_selection(select: Option<Command>, action: KeyAction) -> KeyAction {
    match (select, action) {
        (Some(cmd), KeyAction::SendCommand(next)) => KeyAction::MultiCommand(vec![cmd, next]),
        (Some(cmd), KeyAction::MultiCommand(mut cmds)) => {
            cmds.insert(0, cmd);
            KeyAction::MultiCommand(cmds)
        }
        (Some(cmd), KeyAction::Continue) => KeyAction::SendCommand(cmd),
        (_, action) => action,
    }
}

/// Result of handling a key press.
enum KeyAction {
    /// Do nothing special.
    Continue,
    /// Send a command to the daemon.
    SendCommand(Command),
    /// Send multiple commands to the daemon.
    #[allow(dead_code)]
    MultiCommand(Vec<Command>),
    /// Quit: send shutdown to daemon and exit.
    Quit,
    /// Detach: exit client but keep daemon running (Ctrl+Z / Ctrl+C).
    Detach,
    /// Open browser for Deezer web login.
    WebLogin,
    /// Download and install an update, then restart.
    PerformUpdate {
        version: String,
        download_url: String,
    },
}

// ── Update check & install ──────────────────────────────────────────

/// Wait for the daemon to fully exit before launching the new binary.
/// Sends SIGTERM if the daemon is still alive after a grace period.
async fn wait_for_daemon_exit() {
    let sock = socket_path();
    let pid_file = pid_path();

    // Read daemon PID for fallback kill
    let daemon_pid: Option<u32> = std::fs::read_to_string(&pid_file)
        .ok()
        .and_then(|s| s.trim().parse().ok());

    // Poll until socket disappears (daemon cleaned up) — up to 3 seconds
    for i in 0..30 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if !sock.exists() {
            return; // daemon exited cleanly
        }
        // After 1s with no clean exit, send SIGTERM to be sure
        #[cfg(unix)]
        if i == 10 {
            if let Some(pid) = daemon_pid {
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
            }
        }
    }

    // Last resort: SIGKILL and remove stale files manually
    #[cfg(unix)]
    if let Some(pid) = daemon_pid {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
    let _ = std::fs::remove_file(&sock);
    let _ = std::fs::remove_file(&pid_file);
}

/// Profile selection uses public IDs only; credentials stay in the daemon.
fn handle_family_profile_key(view: &mut ViewState, key: KeyEvent) -> KeyAction {
    if view.login_loading || view.family_profiles.is_empty() {
        return KeyAction::Continue;
    }
    match key.code {
        code if view.is_nav_up(code) => {
            view.family_profile_selected = view.family_profile_selected.saturating_sub(1)
        }
        code if view.is_nav_down(code) => {
            view.family_profile_selected =
                (view.family_profile_selected + 1).min(view.family_profiles.len() - 1)
        }
        KeyCode::Enter => {
            let profile_id = view.family_profiles[view.family_profile_selected].user_id;
            view.login_loading = true;
            return KeyAction::SendCommand(Command::SelectFamilyProfile { profile_id });
        }
        // Back to the profile in use before Settings → Change profile, or
        // log out when there is none (first login, failed remembered profile).
        KeyCode::Esc => {
            return match view.family_profile_back() {
                Some(profile_id) => {
                    view.login_loading = true;
                    KeyAction::SendCommand(Command::SelectFamilyProfile { profile_id })
                }
                None => KeyAction::SendCommand(Command::Logout),
            };
        }
        _ => {}
    }
    KeyAction::Continue
}

/// Picker row of `profile_id` in `profiles`, or the first one.
fn family_profile_index(
    profiles: &[deezer_core::api::models::FamilyProfile],
    profile_id: Option<u64>,
) -> usize {
    profile_id
        .and_then(|id| profiles.iter().position(|p| p.user_id == id))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::common::tab_rects;

    #[test]
    fn family_picker_sends_chosen_id_and_blocks_duplicate_submissions() {
        let snap = DaemonSnapshot {
            family_profiles: vec![
                deezer_core::api::models::FamilyProfile {
                    user_id: 10,
                    name: "Admin".into(),
                },
                deezer_core::api::models::FamilyProfile {
                    user_id: 20,
                    name: "Profile".into(),
                },
            ],
            ..DaemonSnapshot::default()
        };
        let mut view = ViewState::from_snapshot(&snap);
        handle_family_profile_key(&mut view, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        let action =
            handle_family_profile_key(&mut view, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            action,
            KeyAction::SendCommand(Command::SelectFamilyProfile { profile_id: 20 })
        ));
        assert!(matches!(
            handle_family_profile_key(&mut view, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            KeyAction::Continue
        ));
        view.login_loading = false;
        assert!(matches!(
            handle_family_profile_key(&mut view, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            KeyAction::SendCommand(Command::Logout)
        ));
    }

    #[test]
    fn family_picker_follows_vim_keys_setting() {
        let profile = |id: u64| deezer_core::api::models::FamilyProfile {
            user_id: id,
            name: format!("Profile {id}"),
        };
        let snap = DaemonSnapshot {
            family_profiles: vec![profile(10), profile(20)],
            ..DaemonSnapshot::default()
        };
        let mut view = ViewState::from_snapshot(&snap);
        let j = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
        view.vim_keys = false;
        handle_family_profile_key(&mut view, j);
        assert_eq!(view.family_profile_selected, 0);
        view.vim_keys = true;
        handle_family_profile_key(&mut view, j);
        assert_eq!(view.family_profile_selected, 1);
        handle_family_profile_key(
            &mut view,
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
        );
        assert_eq!(view.family_profile_selected, 0);
    }

    fn family_profile(id: u64) -> deezer_core::api::models::FamilyProfile {
        deezer_core::api::models::FamilyProfile {
            user_id: id,
            name: format!("Profile {id}"),
        }
    }

    #[test]
    fn family_picker_esc_goes_back_to_the_previous_profile_or_logs_out() {
        let snap = DaemonSnapshot {
            family_profiles: vec![family_profile(10), family_profile(20)],
            family_profile_previous: Some(20),
            ..DaemonSnapshot::default()
        };
        let mut view = ViewState::from_snapshot(&snap);
        let esc = KeyEvent::from(KeyCode::Esc);
        assert!(matches!(
            handle_family_profile_key(&mut view, esc),
            KeyAction::SendCommand(Command::SelectFamilyProfile { profile_id: 20 })
        ));
        assert!(view.login_loading);

        // A previous profile the picker no longer lists, or none at all.
        view.login_loading = false;
        for previous in [Some(30), None] {
            view.family_profile_previous = previous;
            assert!(matches!(
                handle_family_profile_key(&mut view, esc),
                KeyAction::SendCommand(Command::Logout)
            ));
        }
    }

    #[test]
    fn family_picker_opens_on_the_previous_profile() {
        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        let picker = DaemonSnapshot {
            family_profiles: vec![family_profile(10), family_profile(20), family_profile(30)],
            family_profile_previous: Some(30),
            ..DaemonSnapshot::default()
        };
        view.update_from_snapshot(picker.clone());
        assert_eq!(view.family_profile_selected, 2);
        // Later snapshots keep the cursor where the user moved it.
        view.family_profile_selected = 0;
        view.update_from_snapshot(picker);
        assert_eq!(view.family_profile_selected, 0);
        // Without a previous profile the picker opens on the first row.
        let fresh = DaemonSnapshot {
            family_profiles: vec![family_profile(10), family_profile(20)],
            ..DaemonSnapshot::default()
        };
        assert_eq!(ViewState::from_snapshot(&fresh).family_profile_selected, 0);
    }

    #[test]
    fn a_family_profile_login_toasts_the_loaded_profile() {
        let logging_in = DaemonSnapshot {
            login_loading: true,
            ..DaemonSnapshot::default()
        };
        let loaded = |switchable: bool| DaemonSnapshot {
            screen: Screen::Main,
            family_switchable: switchable,
            user_name: Some("Kid".into()),
            ..DaemonSnapshot::default()
        };
        let toast = |view: &ViewState| view.toast.as_ref().map(|t| t.message.clone());

        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        view.update_from_snapshot(logging_in.clone());
        view.update_from_snapshot(loaded(true));
        assert_eq!(toast(&view), Some(t().fmt_profile_loaded("Kid")));

        // A single profile: nothing to tell apart.
        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        view.update_from_snapshot(logging_in);
        view.update_from_snapshot(loaded(false));
        assert_eq!(toast(&view), None);

        // Attaching to a daemon that is already logged in.
        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        view.update_from_snapshot(loaded(true));
        assert_eq!(toast(&view), None);
    }

    #[tokio::test]
    async fn family_picker_hint_names_what_esc_does_and_rows_are_clickable() {
        let mut client = test_client(&DaemonSnapshot {
            family_profiles: vec![family_profile(10), family_profile(20)],
            family_profile_previous: Some(10),
            ..DaemonSnapshot::default()
        });
        let s = t();
        let text = drawn_text(&mut client);
        assert!(text.contains(s.family_profile_esc_back));
        assert!(!text.contains(s.family_profile_esc_logout));

        // An error keeps the hint on the line below.
        client.view.login_error = Some("Profile refused".into());
        client.view.family_profile_previous = None;
        let text = drawn_text(&mut client);
        assert!(text.contains("Profile refused"));
        assert!(text.contains(s.family_profile_esc_logout));

        // A click on a row connects to that profile; below the list, nothing.
        let (rows, _) = client.view.login_profile_rows.get().unwrap();
        assert!(matches!(
            client.handle_left_click(rows.x + 2, rows.y + 1),
            KeyAction::SendCommand(Command::SelectFamilyProfile { profile_id: 20 })
        ));
        client.view.login_loading = false;
        assert!(matches!(
            client.handle_left_click(rows.x + 2, rows.y + 2),
            KeyAction::Continue
        ));
        assert_eq!(client.view.family_profile_selected, 1);
    }

    /// A client wired to a dead socket, for driving key/click handling.
    fn test_client(snapshot: &DaemonSnapshot) -> Client {
        let (socket, _peer) = UnixStream::pair().unwrap();
        let (_, writer) = socket.into_split();
        let (_, server_rx) = mpsc::unbounded_channel();
        let (image_tx, image_rx) = mpsc::unbounded_channel();
        let (custom_action_tx, custom_action_rx) = mpsc::unbounded_channel();
        Client {
            view: ViewState::from_snapshot(snapshot),
            server_rx,
            writer,
            picker: Picker::halfblocks(),
            image_tx,
            image_rx,
            image_cache: HashMap::new(),
            last_click: None,
            last_terminal_title: String::new(),
            custom_action_tx,
            custom_action_rx,
        }
    }

    fn test_track(id: &str) -> TrackData {
        serde_json::from_value(serde_json::json!({
            "SNG_ID": id,
            "SNG_TITLE": format!("Title {id}"),
            "ART_NAME": "artist",
        }))
        .unwrap()
    }

    fn mix_seed(action: KeyAction) -> Option<String> {
        match action {
            KeyAction::SendCommand(Command::StartMix { track_id }) => Some(track_id),
            _ => None,
        }
    }

    #[tokio::test]
    async fn mix_key_seeds_from_the_focused_track_then_the_playing_one() {
        let m = || KeyEvent::from(KeyCode::Char('m'));
        // Nothing playing: the focused search result seeds the mix.
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            search_display: vec![
                DisplayItem::from_track(&test_track("1")),
                DisplayItem::from_track(&test_track("2")),
            ],
            search_selected: 1,
            ..DaemonSnapshot::default()
        });
        assert_eq!(mix_seed(client.handle_key(m())).as_deref(), Some("2"));

        // Focus on another track than the one playing: the focused one wins.
        client.view.current_track = Some(test_track("9"));
        client.view.search_selected = 0;
        assert_eq!(mix_seed(client.handle_key(m())).as_deref(), Some("1"));

        // No track row focused: fall back to the playing track.
        client.view.search_display.clear();
        assert_eq!(mix_seed(client.handle_key(m())).as_deref(), Some("9"));

        // Inside a detail overlay too.
        client.view.overlay = Some(Overlay::WaitingList { selected: 1 });
        client.view.queue = vec![test_track("9"), test_track("5")];
        assert_eq!(mix_seed(client.handle_key(m())).as_deref(), Some("5"));
    }

    #[tokio::test]
    async fn like_keys_target_the_focused_track_the_playing_one_or_the_open_page() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            ..DaemonSnapshot::default()
        });
        client.view.vim_keys = false; // l likes, it does not move right
        client.view.current_track = Some(test_track("9"));
        client.view.queue = vec![test_track("9"), test_track("5")];
        client.view.overlay = Some(Overlay::WaitingList { selected: 1 });
        assert!(matches!(
            client.handle_key(KeyEvent::from(KeyCode::Char('f'))),
            KeyAction::SendCommand(Command::StartFlow)
        ));
        let liked = |action: KeyAction| match action {
            KeyAction::SendCommand(Command::AddFavorite { track_id }) => Some(track_id),
            _ => None,
        };
        let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);
        // l: the focused track; L: the playing one, also in a detail view.
        assert_eq!(
            liked(client.handle_key(KeyEvent::from(KeyCode::Char('l')))).as_deref(),
            Some("5")
        );
        assert_eq!(
            liked(client.handle_key(KeyEvent::from(KeyCode::Char('L')))).as_deref(),
            Some("9")
        );
        // Ctrl+L is for album and artist pages only.
        assert!(matches!(client.handle_key(ctrl_l), KeyAction::Continue));

        // On the main screen with nothing focused, l does nothing.
        client.view.overlay = None;
        client.view.favorite_track_ids.clear();
        assert!(matches!(
            client.handle_key(KeyEvent::from(KeyCode::Char('l'))),
            KeyAction::Continue
        ));

        // Album page: Ctrl+L toggles the album, whose ♥ shows by its title.
        client.view.album_detail = Some(AlbumDetail {
            album_id: "77".into(),
            title: "Palace".into(),
            artist: "Band".into(),
            nb_tracks: 1,
            release_date: String::new(),
            cover_url: String::new(),
            label: String::new(),
            tracks: vec![test_track("5")],
        });
        client.view.overlay = Some(Overlay::AlbumDetail { from_artist: false });
        assert!(matches!(
            client.handle_key(ctrl_l),
            KeyAction::SendCommand(Command::AddFavoriteAlbum { album_id }) if album_id == "77"
        ));
        assert!(!drawn_text(&mut client).contains("Palace ♥"));
        client.view.favorite_album_ids = vec!["77".into()];
        assert!(drawn_text(&mut client).contains("Palace ♥"));
        // The hints sit at the bottom of the scrollable left column.
        client.view.album_detail_left_scroll = u16::MAX;
        assert!(drawn_text(&mut client).contains("Ctrl+L"));
        assert!(matches!(
            client.handle_key(ctrl_l),
            KeyAction::SendCommand(Command::RemoveFavoriteAlbum { album_id }) if album_id == "77"
        ));
    }

    #[tokio::test]
    async fn albums_and_artists_are_liked_and_marked_in_search_and_on_artist_pages() {
        let album = DisplayItem::from_album(&AlbumData {
            album_id: "a1".into(),
            title: "Record".into(),
            artist: "Band".into(),
            nb_tracks: 1,
            release_date: String::new(),
            nb_fan: 0,
        });
        let artist = DisplayItem::from_artist(
            &serde_json::from_value(serde_json::json!({"ART_ID": "r1", "ART_NAME": "Band"}))
                .unwrap(),
        );
        let mut track = DisplayItem::from_track(&test_track("t1"));
        track.album_id = Some("a1".into());
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            search_display: vec![track, album, artist],
            ..DaemonSnapshot::default()
        });
        client.view.vim_keys = false;
        let l = || KeyEvent::from(KeyCode::Char('l'));

        // A track row likes the track, not the album it also points to.
        assert!(matches!(
            client.handle_key(l()),
            KeyAction::SendCommand(Command::AddFavorite { track_id }) if track_id == "t1"
        ));
        client.view.search_selected = 1;
        assert!(matches!(
            client.handle_key(l()),
            KeyAction::SendCommand(Command::AddFavoriteAlbum { album_id }) if album_id == "a1"
        ));
        client.view.search_selected = 2;
        assert!(matches!(
            client.handle_key(l()),
            KeyAction::SendCommand(Command::AddFavoriteArtist { artist_id }) if artist_id == "r1"
        ));
        // Search marks a favorite album like a favorite track (the first l
        // above already marked the track: start over).
        client.view.favorite_track_ids.clear();
        assert!(!drawn_text(&mut client).contains('♥'));
        client.view.favorite_album_ids = vec!["a1".into()];
        assert!(drawn_text(&mut client).contains('♥'));

        // Artist page: ♥ in the status column of a favorite album.
        client.view.artist_detail = Some(ArtistDetail {
            artist_id: "r1".into(),
            name: "Band".into(),
            nb_fan: 0,
            picture_url: String::new(),
            top_tracks: Vec::new(),
            albums: vec![deezer_core::api::models::ArtistAlbumEntry {
                album_id: "a1".into(),
                title: "Record".into(),
                release_date: String::new(),
                fans: 0,
                record_type: "album".into(),
                cover_url: String::new(),
            }],
            similar_artists: Vec::new(),
        });
        client.view.artist_detail_sub_tab = ArtistSubTab::Albums;
        client.view.overlay = Some(Overlay::ArtistDetail);
        client.view.artist_detail_left_focused = false;
        let text = drawn_text(&mut client);
        let row = text.lines().find(|l| l.contains("Record")).unwrap();
        let heart = row.find('♥').expect("♥ on the album row");
        assert!(heart < row.find("Record").unwrap(), "{row}");
    }

    #[tokio::test]
    async fn genre_page_albums_take_likes_and_show_them_in_the_status_column() {
        let album = AlbumData {
            album_id: "a1".into(),
            title: "Record".into(),
            artist: "Band".into(),
            nb_tracks: 1,
            release_date: String::new(),
            nb_fan: 0,
        };
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            ..DaemonSnapshot::default()
        });
        client.view.vim_keys = false;
        client.view.genre_detail = Some(deezer_core::api::models::GenreDetail {
            genre_id: 132,
            name: "Pop".into(),
            tracks: Vec::new(),
            new_releases: Vec::new(),
            albums: vec![album],
            artists: Vec::new(),
            playlists: Vec::new(),
            radios: Vec::new(),
        });
        client.view.overlay = Some(Overlay::GenreDetail {
            sub_tab: GenreDetailSubTab::Albums,
            selected: 0,
        });
        assert!(matches!(
            client.handle_key(KeyEvent::from(KeyCode::Char('l'))),
            KeyAction::SendCommand(Command::AddFavoriteAlbum { album_id }) if album_id == "a1"
        ));
        client.view.favorite_album_ids = vec!["a1".into()];
        let text = drawn_text(&mut client);
        let row = text.lines().find(|l| l.contains("Record")).unwrap();
        let heart = row.find('♥').expect("♥ on the album row");
        assert!(heart < row.find("Record").unwrap(), "{row}");
        assert!(!row.contains("  1 "), "no numbering column: {row}");
    }

    fn drawn_text(client: &mut Client) -> String {
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
        terminal
            .draw(|frame| ui::draw(frame, &mut client.view))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test]
    async fn change_profile_is_a_separate_settings_section_for_family_admins() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            ..DaemonSnapshot::default()
        });
        let down = || KeyEvent::from(KeyCode::Down);
        let settings = |c: &Client| match c.view.overlay {
            Some(Overlay::Settings { selected }) => Some(selected),
            _ => None,
        };

        let quit_row = client.view.settings_quit_row();
        let change_profile_row = client.view.settings_change_profile_row();

        // Regular account: no section, Quit is the last entry.
        client.view.overlay = Some(Overlay::Settings { selected: quit_row });
        assert!(!drawn_text(&mut client).contains(t().settings_family_account));
        client.handle_key(down());
        assert_eq!(settings(&client), Some(quit_row));

        // Family administrator: the cursor jumps over the blank line and label.
        client.view.family_switchable = true;
        let text = drawn_text(&mut client);
        assert!(text.contains(t().settings_family_account));
        assert!(text.contains(t().settings_change_profile));
        client.handle_key(down());
        assert_eq!(settings(&client), Some(change_profile_row));
        client.handle_key(down());
        assert_eq!(settings(&client), Some(change_profile_row));
        client.handle_key(KeyEvent::from(KeyCode::Up));
        assert_eq!(settings(&client), Some(quit_row));

        // Clicking the blank line or the label does nothing.
        let top = client.view.click.borrow().rows.unwrap().area;
        for row in [quit_row + 1, quit_row + 2] {
            assert!(matches!(
                client.handle_left_click(top.x + 4, top.y + row as u16),
                KeyAction::Continue
            ));
            assert_eq!(settings(&client), Some(quit_row));
        }
        // Clicking the entry switches profile and closes Settings.
        assert!(matches!(
            client.handle_left_click(top.x + 4, top.y + change_profile_row as u16),
            KeyAction::SendCommand(Command::SwitchFamilyProfile)
        ));
        assert_eq!(settings(&client), None);
    }

    #[tokio::test]
    async fn mix_shortcut_uses_the_theme_shortcut_style() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            ..DaemonSnapshot::default()
        });
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
        terminal
            .draw(|frame| ui::draw(frame, &mut client.view))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let label: Vec<String> = format!("m {}", t().mix).chars().map(String::from).collect();
        let width = buffer.area.width;
        let (x, y) = (0..buffer.area.height)
            .flat_map(|y| (0..width - label.len() as u16).map(move |x| (x, y)))
            .find(|&(x, y)| {
                label
                    .iter()
                    .enumerate()
                    .all(|(i, c)| buffer[(x + i as u16, y)].symbol() == c)
            })
            .expect("Mix shortcut drawn");
        let key = Theme::shortcut_key();
        assert_eq!(buffer[(x, y)].fg, key.fg.unwrap());
        assert_eq!(buffer[(x + 2, y)].fg, Theme::dim().fg.unwrap());
    }

    #[test]
    fn reopened_window_keeps_sub_tab_cursor_and_filter() {
        let genres = vec![
            GenreItem {
                id: 1,
                name: "Rock Classics".into(),
            },
            GenreItem {
                id: 2,
                name: "Pop".into(),
            },
            GenreItem {
                id: 3,
                name: "Hard Rock".into(),
            },
            GenreItem {
                id: 4,
                name: "Indie Rock".into(),
            },
        ];
        let radios = vec![
            RadioItem {
                id: 10,
                title: "Jazz Classics".into(),
            },
            RadioItem {
                id: 11,
                title: "Smooth Jazz".into(),
            },
        ];
        let moods = vec![
            MoodEntry {
                id: "1".into(),
                title: "Chill".into(),
                ..MoodEntry::default()
            },
            MoodEntry {
                id: "2".into(),
                title: "Focus".into(),
                ..MoodEntry::default()
            },
        ];
        let snap = DaemonSnapshot {
            screen: Screen::Main,
            nav_overlay: Some(NavOverlay::GenreDetail),
            genres,
            radios,
            moods,
            ..DaemonSnapshot::default()
        };
        let mut view = ViewState::from_snapshot(&snap);
        view.overlay = Some(Overlay::GenreDetail {
            sub_tab: GenreDetailSubTab::NewReleases,
            selected: 4,
        });
        view.genres_filter_input = "rock".into();
        view.apply_genres_filter();
        view.genres_selected = 2;
        view.radio_filter_input = "jazz".into();
        view.apply_radio_filter();
        view.radios_selected = 1;
        view.moods_selected = 1;

        let mut reopened = ViewState::awaiting_daemon();
        reopened.update_from_snapshot(DaemonSnapshot {
            view_memory: view.memory(),
            ..snap
        });
        assert_eq!(reopened.overlay, view.overlay);
        assert_eq!(reopened.genres_filter_input, "rock");
        assert_eq!(reopened.genres_selected, 2);
        assert_eq!(reopened.radio_filter_input, "jazz");
        assert_eq!(reopened.radios_selected, 1);
        assert_eq!(reopened.moods_selected, 1);
    }

    #[test]
    fn logout_clears_all_view_memory() {
        let mut view = ViewState::from_snapshot(&DaemonSnapshot {
            screen: Screen::Main,
            ..DaemonSnapshot::default()
        });
        view.search_input = "daft punk".into();
        view.favorites_filter_input = "love".into();
        view.favorites_filter_selected = 3;
        view.moods_selected = 2;
        view.radio_filter_input = "jazz".into();
        view.radios_selected = 1;
        view.genres_filter_input = "rock".into();
        view.genres_selected = 2;
        view.offline_filter_input = "live".into();
        view.offline_filter_selected = 4;
        view.album_detail_selected = 5;
        view.artist_detail_selected = 6;
        view.artist_detail_sub_tab = ArtistSubTab::Albums;
        view.playlist_detail_filter_input = "mix".into();
        view.playlist_detail_sort = PlaylistSort::Title;
        view.overlay = Some(Overlay::PlaylistDetail { selected: 7 });

        view.update_from_snapshot(DaemonSnapshot {
            screen: Screen::Login,
            ..DaemonSnapshot::default()
        });

        assert_eq!(view.memory(), ViewMemory::default());
        assert!(view.overlay.is_none());
        assert!(view.overlay_stack.is_empty());
    }

    #[tokio::test]
    async fn discovery_activates_the_album_in_the_clicked_row() {
        let albums =
            [("123", "First album"), ("456", "Second album")].map(|(id, title)| AlbumData {
                album_id: id.into(),
                title: title.into(),
                artist: "Test artist".into(),
                nb_tracks: 0,
                release_date: "2026-11-20".into(),
                nb_fan: 0,
            });
        let snapshot = DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Explore,
            explore_category: ExploreCategory::Discovery,
            new_releases: albums.into(),
            ..DaemonSnapshot::default()
        };
        let mut client = test_client(&snapshot);
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| ui::draw(frame, &mut client.view))
            .unwrap();

        assert!(matches!(
            client.handle_key(KeyEvent::from(KeyCode::Down)),
            KeyAction::SendCommand(Command::SelectDown)
        ));
        let second_row = client.view.click.borrow().rows.unwrap().area.y + 1;
        let row_text: String = (0..80)
            .map(|x| terminal.backend().buffer()[(x, second_row)].symbol())
            .collect();
        assert!(row_text.contains("Second album"));

        assert!(matches!(
            client.handle_left_click(4, second_row),
            KeyAction::SendCommand(Command::SelectIndex { index: 1 })
        ));
        assert!(matches!(
            client.handle_left_click(4, second_row),
            KeyAction::MultiCommand(commands) if matches!(
                commands.as_slice(),
                [Command::SelectIndex { index: 1 }, Command::GetAlbumDetail { album_id }]
                    if album_id == "456"
            )
        ));
        assert!(matches!(
            client.view.overlay,
            Some(Overlay::AlbumDetail { from_artist: false })
        ));
    }

    fn rows(y: u16, height: u16, offset: usize, len: usize) -> RowsArea {
        RowsArea {
            area: Rect {
                x: 0,
                y,
                width: 40,
                height,
            },
            offset,
            len,
            kind: RowsKind::Tab,
        }
    }

    fn title_track(title: &str, artist: &str) -> TrackData {
        serde_json::from_value(serde_json::json!({
            "SNG_ID": "42",
            "SNG_TITLE": title,
            "ART_NAME": artist,
        }))
        .expect("track fixture")
    }

    #[test]
    fn terminal_title_marks_favorites_with_a_heart() {
        let track = title_track("Song", "Artist");
        assert_eq!(
            Client::terminal_title("▶", &track, true),
            "deezer-tui: ▶ ♥ Song — Artist"
        );
        assert_eq!(
            Client::terminal_title("⏸", &track, false),
            "deezer-tui: ⏸ Song — Artist"
        );
    }

    /// A raw BEL in the metadata would terminate the OSC title string early.
    #[test]
    fn terminal_title_strips_control_characters() {
        let track = title_track("So\x07ng", "Art\nist");
        let title = Client::terminal_title("▶", &track, true);
        assert!(!title.contains('\x07') && !title.contains('\n'), "{title}");
    }

    #[test]
    fn row_index_accounts_for_scroll_offset() {
        let rows = rows(5, 4, 10, 20);
        assert_eq!(rows.index_at(0, 4), None, "above the first row");
        assert_eq!(rows.index_at(0, 5), Some(10));
        assert_eq!(rows.index_at(0, 8), Some(13));
        assert_eq!(rows.index_at(0, 9), None, "below the last visible row");
    }

    #[test]
    fn row_index_ignores_clicks_past_the_last_item() {
        // Three items drawn in a four-row area: the empty row is not clickable.
        let rows = rows(0, 4, 0, 3);
        assert_eq!(rows.index_at(0, 2), Some(2));
        assert_eq!(rows.index_at(0, 3), None);
    }

    #[test]
    fn tab_rects_match_ratatui_padding_and_dividers() {
        // Ratatui draws " Aa | Bbb | C ": one space each side, one-cell divider.
        let area = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 1,
        };
        let rects = tab_rects(area, &["Aa", "Bbb", "C"]);
        assert_eq!(rects.len(), 3);
        assert_eq!((rects[0].x, rects[0].width), (0, 4));
        assert_eq!((rects[1].x, rects[1].width), (5, 5));
        assert_eq!((rects[2].x, rects[2].width), (11, 3));
    }

    #[test]
    fn tab_rects_clip_the_last_visible_tab() {
        // " Aa " then "|", leaving 1 cell of " Bbb " on screen — still clickable.
        let area = Rect {
            x: 0,
            y: 0,
            width: 6,
            height: 1,
        };
        let rects = tab_rects(area, &["Aa", "Bbb", "C"]);
        assert_eq!(rects.len(), 2);
        assert_eq!((rects[1].x, rects[1].width), (5, 1));
    }

    #[test]
    fn every_filter_input_suppresses_single_letter_shortcuts() {
        // `i` and `?` are handled before the per-screen dispatch, so every
        // filter flag must be reported here — the offline playlist filter was
        // missing and swallowed `i` into the info modal (issue #28).
        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        assert!(!view.is_text_input_active());

        let flags: [fn(&mut ViewState, bool); 6] = [
            |v, b| v.radio_filter_typing = b,
            |v, b| v.genres_filter_typing = b,
            |v, b| v.favorites_filter_typing = b,
            |v, b| v.offline_filter_typing = b,
            |v, b| v.offline_detail_filter_typing = b,
            |v, b| v.playlist_detail_filter_typing = b,
        ];
        for set in flags {
            set(&mut view, true);
            assert!(view.is_text_input_active());
            set(&mut view, false);
            assert!(!view.is_text_input_active());
        }

        view.input_mode = InputMode::Typing;
        assert!(view.is_text_input_active());
    }

    #[test]
    fn playlist_detail_filter_maps_to_original_indices() {
        fn track(id: &str, title: &str, artist: &str) -> TrackData {
            serde_json::from_value(serde_json::json!({
                "SNG_ID": id,
                "SNG_TITLE": title,
                "ART_NAME": artist,
            }))
            .unwrap()
        }

        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        view.playlist_detail = Some(PlaylistDetail {
            playlist_id: "1".into(),
            title: "Mix".into(),
            creator: "Me".into(),
            nb_tracks: 3,
            tracks: vec![
                track("10", "Alpha", "A"),
                track("20", "Beta", "B"),
                track("30", "Alfetta", "C"),
            ],
        });

        // No filter → every track, identity indices.
        let all = view.playlist_detail_tracks_filtered();
        assert_eq!(all.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2]);

        // A filter that matches a single title keeps that track's real index,
        // so playback targets the right position in the full playlist.
        view.playlist_detail_filter_input = "beta".into();
        let filtered = view.playlist_detail_tracks_filtered();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].0, 1);
        assert_eq!(filtered[0].1.title, "Beta");
    }

    #[test]
    fn jump_target_moves_to_ends_and_by_page() {
        // 50 rows, 10 visible, cursor on row 12.
        assert_eq!(jump_target(KeyCode::Home, 12, 50, 10), 0);
        assert_eq!(jump_target(KeyCode::End, 12, 50, 10), 49);
        assert_eq!(jump_target(KeyCode::PageDown, 12, 50, 10), 22);
        assert_eq!(jump_target(KeyCode::PageUp, 12, 50, 10), 2);
        // Clamped at both ends.
        assert_eq!(jump_target(KeyCode::PageDown, 45, 50, 10), 49);
        assert_eq!(jump_target(KeyCode::PageUp, 3, 50, 10), 0);
        // A stale cursor past the end and a zero-height area stay in range.
        assert_eq!(jump_target(KeyCode::PageUp, 80, 50, 10), 49);
        assert_eq!(jump_target(KeyCode::PageDown, 0, 50, 0), 1);
    }

    #[test]
    fn playlist_sort_orders_and_breaks_ties_by_playlist_order() {
        fn track(title: &str, artist: &str, album: &str, dur: u64, added: u64) -> TrackData {
            serde_json::from_value(serde_json::json!({
                "SNG_ID": title,
                "SNG_TITLE": title,
                "ART_NAME": artist,
                "ALB_TITLE": album,
                "DURATION": dur.to_string(),
                "DATE_ADD": added,
            }))
            .unwrap()
        }
        let tracks = vec![
            track("beta", "Zed", "B-side", 200, 30),
            track("Alpha", "abba", "Gold", 100, 10),
            track("gamma", "Zed", "A-side", 300, 20),
            track("delta", "ABBA", "Gold", 150, 40),
        ];

        assert_eq!(PlaylistSort::Default.order(&tracks), [0, 1, 2, 3]);
        assert_eq!(PlaylistSort::RecentlyAdded.order(&tracks), [3, 0, 2, 1]);
        assert_eq!(PlaylistSort::Title.order(&tracks), [1, 0, 3, 2]);
        // Case-insensitive; same artist grouped by album, then playlist order.
        assert_eq!(PlaylistSort::Artist.order(&tracks), [1, 3, 2, 0]);
        assert_eq!(PlaylistSort::Album.order(&tracks), [2, 0, 1, 3]);
        assert_eq!(PlaylistSort::Duration.order(&tracks), [1, 3, 0, 2]);

        // No DATE_ADD at all → newest first means reverse playlist order.
        let undated: Vec<TrackData> = tracks
            .into_iter()
            .map(|mut t| {
                t.date_add = 0;
                t
            })
            .collect();
        assert_eq!(PlaylistSort::RecentlyAdded.order(&undated), [3, 2, 1, 0]);

        // The cycle visits every mode and comes back.
        let mut sort = PlaylistSort::Default;
        for _ in 0..6 {
            sort = sort.next();
        }
        assert_eq!(sort, PlaylistSort::Default);
    }

    #[test]
    fn playlist_detail_sort_applies_before_filter_and_drives_the_queue() {
        fn track(id: &str, title: &str) -> TrackData {
            serde_json::from_value(serde_json::json!({
                "SNG_ID": id,
                "SNG_TITLE": title,
                "ART_NAME": "A",
            }))
            .unwrap()
        }
        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        view.playlist_detail = Some(PlaylistDetail {
            playlist_id: "1".into(),
            title: "Mix".into(),
            creator: "Me".into(),
            nb_tracks: 3,
            tracks: vec![
                track("10", "Charlie"),
                track("20", "Alpha"),
                track("30", "Bravo"),
            ],
        });

        // Unsorted: the queue keeps the playlist order.
        match view.play_from_playlist(1) {
            Command::PlayFromPlaylist { index, order } => {
                assert_eq!(index, 1);
                assert!(order.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }

        view.playlist_detail_sort = PlaylistSort::Title;
        let shown: Vec<usize> = view
            .playlist_detail_tracks_filtered()
            .iter()
            .map(|(i, _)| *i)
            .collect();
        assert_eq!(shown, [1, 2, 0]);

        // The filter narrows the view, but the queue is the full sorted playlist.
        view.playlist_detail_filter_input = "br".into();
        let shown = view.playlist_detail_tracks_filtered();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].0, 2);
        match view.play_from_playlist(2) {
            Command::PlayFromPlaylist { index, order } => {
                assert_eq!(index, 2);
                assert_eq!(order, [1, 2, 0]);
            }
            other => panic!("unexpected {other:?}"),
        }

        // Re-opening resets both.
        view.reset_playlist_detail_filter();
        assert_eq!(view.playlist_detail_sort, PlaylistSort::Default);
        assert!(view.playlist_detail_filter_input.is_empty());
    }

    #[test]
    fn is_track_favorite_checks_favorite_ids_and_favorites_list() {
        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        assert!(!view.is_track_favorite("123"));

        view.favorite_track_ids.push("123".into());
        assert!(view.is_track_favorite("123"));
        assert!(!view.is_track_favorite("456"));

        let snap = DaemonSnapshot {
            favorite_track_ids: vec!["456".into()],
            ..DaemonSnapshot::default()
        };
        view.update_from_snapshot(snap);
        assert!(!view.is_track_favorite("123"));
        assert!(view.is_track_favorite("456"));
    }

    #[test]
    fn vim_keys_navigation_behavior() {
        use crossterm::event::KeyCode;

        let mut view = ViewState::from_snapshot(&DaemonSnapshot::default());
        assert!(!view.vim_keys);

        // Arrows always work
        assert!(view.is_nav_up(KeyCode::Up));
        assert!(view.is_nav_down(KeyCode::Down));
        assert!(view.is_nav_left(KeyCode::Left));
        assert!(view.is_nav_right(KeyCode::Right));

        // Vim keys disabled by default
        assert!(!view.is_nav_up(KeyCode::Char('k')));
        assert!(!view.is_nav_down(KeyCode::Char('j')));
        assert!(!view.is_nav_left(KeyCode::Char('h')));
        assert!(!view.is_nav_right(KeyCode::Char('l')));

        // Enable vim keys
        view.vim_keys = true;
        assert!(view.is_nav_up(KeyCode::Char('k')));
        assert!(view.is_nav_down(KeyCode::Char('j')));
        assert!(view.is_nav_left(KeyCode::Char('h')));
        assert!(view.is_nav_right(KeyCode::Char('l')));
        assert!(view.is_nav_up(KeyCode::Up));
    }

    #[test]
    fn confirm_remove_favorite_popup_structure() {
        let track: TrackData = serde_json::from_value(serde_json::json!({
            "SNG_ID": "999",
            "SNG_TITLE": "Test Track",
            "ART_NAME": "Test Artist",
        }))
        .unwrap();
        let popup = PopupMenu::confirm_remove_favorite(track);
        assert_eq!(popup.track().unwrap().track_id, "999");
        assert!(popup.is_favorite);
        match popup.sub_menu {
            Some(SubMenu::ConfirmRemoveFavorite { confirm_yes }) => {
                assert!(!confirm_yes);
            }
            _ => panic!("Expected ConfirmRemoveFavorite sub_menu"),
        }
    }

    fn drawn_text_sized(client: &mut Client, width: u16, height: u16) -> String {
        let mut terminal =
            Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| ui::draw(frame, &mut client.view))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test]
    async fn modern_layout_shows_sidebar_wide_and_breadcrumb_narrow_or_collapsed() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Favorites,
            favorites_category: FavoritesCategory::Tracks,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;

        // Wide terminal (120×34): sidebar is visible with group headers.
        let wide = drawn_text_sized(&mut client, 120, 34);
        assert!(client.view.sidebar_visible);
        assert!(wide.contains(t().sidebar_library));
        assert!(wide.contains(t().sidebar_explore));

        // Ctrl+B collapses the sidebar into the compact breadcrumb header.
        client.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        let collapsed = drawn_text_sized(&mut client, 120, 34);
        assert!(!client.view.sidebar_visible);
        assert!(collapsed.contains('›'));
        assert!(collapsed.contains("Tab"));

        // Expand again, then shrink below SIDEBAR_MIN_TERMINAL_WIDTH: auto-collapses
        // and omits the redundant `› Category` suffix on the top header line.
        client.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        let narrow = drawn_text_sized(&mut client, 80, 24);
        assert!(!client.view.sidebar_visible);
        let narrow_top = narrow.lines().next().unwrap();
        assert!(narrow_top.contains(t().tab_favorites.trim()));
        assert!(!narrow_top.contains('›'));
    }

    #[tokio::test]
    async fn modern_tab_toggles_sidebar_drawer_overlay_on_narrow_screen() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;

        // Narrow terminal (80×24): sidebar is hidden initially.
        let _ = drawn_text_sized(&mut client, 80, 24);
        assert!(!client.view.sidebar_visible);
        assert!(!client.view.sidebar_drawer_open);

        // Tab opens the floating sidebar drawer with focus on top of content.
        client.handle_key(KeyEvent::from(KeyCode::Tab));
        assert!(client.view.sidebar_drawer_open);
        assert!(client.view.sidebar_focused);
        let drawer = drawn_text_sized(&mut client, 80, 24);
        assert!(client.view.sidebar_visible);
        assert!(drawer.contains(t().sidebar_library));
        // Drawer shows `Tab` (not `^B`) and covers the full height including the player bar.
        let top_line = drawer.lines().next().unwrap();
        assert!(top_line.contains("Tab"));
        assert!(!top_line.contains("^B"));
        let modal = client.view.click.borrow().modal.expect("drawer modal rect");
        assert_eq!(modal.height, 24);

        // On a short terminal where the menu overflows, a scrollbar is rendered.
        let short_drawer = drawn_text_sized(&mut client, 80, 14);
        assert!(short_drawer.contains('█'));

        // Tab again dismisses the drawer without switching section.
        client.handle_key(KeyEvent::from(KeyCode::Tab));
        assert!(!client.view.sidebar_drawer_open);
        assert!(!client.view.sidebar_focused);

        // Open again, move down to Favorites > RecentlyPlayed, press Enter:
        // activates the section AND closes the drawer automatically.
        client.handle_key(KeyEvent::from(KeyCode::Tab));
        client.handle_key(KeyEvent::from(KeyCode::Down));
        let action = client.handle_key(KeyEvent::from(KeyCode::Enter));
        assert!(!client.view.sidebar_drawer_open);
        assert!(!client.view.sidebar_focused);
        assert!(matches!(
            action,
            KeyAction::MultiCommand(cmds)
                if matches!(
                    cmds.as_slice(),
                    [Command::SetTab { tab: ActiveTab::Favorites }, Command::SetCategory { index: 0 }]
                )
        ));
    }

    #[tokio::test]
    async fn modern_sidebar_keyboard_navigation_live_switches_on_wide_screen() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;
        let _ = drawn_text_sized(&mut client, 120, 34);
        assert!(client.view.sidebar_visible);
        assert!(!client.view.sidebar_focused);

        // Tab focuses the docked sidebar at current item (Search = index 0).
        client.handle_key(KeyEvent::from(KeyCode::Tab));
        assert!(client.view.sidebar_focused);
        assert_eq!(client.view.sidebar_selected, 0);

        // Moving Down immediately switches the page (without needing Enter)
        // while keeping keyboard focus inside the sidebar.
        let down1 = client.handle_key(KeyEvent::from(KeyCode::Down));
        assert!(client.view.sidebar_focused);
        assert_eq!(client.view.sidebar_selected, 1);
        assert!(matches!(
            down1,
            KeyAction::MultiCommand(cmds)
                if matches!(
                    cmds.as_slice(),
                    [Command::SetTab { tab: ActiveTab::Favorites }, Command::SetCategory { index: 0 }]
                )
        ));

        let down2 = client.handle_key(KeyEvent::from(KeyCode::Down));
        assert!(client.view.sidebar_focused);
        assert_eq!(client.view.sidebar_selected, 2);
        assert!(matches!(
            down2,
            KeyAction::MultiCommand(cmds)
                if matches!(
                    cmds.as_slice(),
                    [Command::SetTab { tab: ActiveTab::Favorites }, Command::SetCategory { index: 1 }]
                )
        ));

        // Enter returns focus to the content pane.
        client.handle_key(KeyEvent::from(KeyCode::Enter));
        assert!(!client.view.sidebar_focused);
    }

    #[tokio::test]
    async fn modern_search_blocks_category_switch_without_results_and_narrow_pages_show_sub_sections(
    ) {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;

        // Narrow Search with no results: Left/Right must not cycle Search categories.
        let _ = drawn_text_sized(&mut client, 80, 24);
        assert!(matches!(
            client.handle_key(KeyEvent::from(KeyCode::Right)),
            KeyAction::Continue
        ));
        assert!(matches!(
            client.handle_key(KeyEvent::from(KeyCode::Left)),
            KeyAction::Continue
        ));

        // Narrow Favorites page renders horizontal sub-sections just like before.
        client.view.active_tab = ActiveTab::Favorites;
        client.view.favorites_category = FavoritesCategory::Tracks;
        let narrow_favs = drawn_text_sized(&mut client, 80, 24);
        assert!(narrow_favs.contains(t().favorites_category_label(FavoritesCategory::Playlists)));
        assert!(narrow_favs.contains(t().favorites_category_label(FavoritesCategory::Albums)));

        // Wide docked Favorites hides the redundant horizontal sub-sections bar
        // (they are already shown in the docked sidebar).
        let _ = drawn_text_sized(&mut client, 120, 34);
        assert!(client.view.has_docked_sidebar());
    }

    #[tokio::test]
    async fn settings_toggles_between_modern_and_classic_layout() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Favorites,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;
        let layout_row = client
            .view
            .settings_entries()
            .iter()
            .position(|&e| e == SettingsEntry::Layout)
            .unwrap();
        client.view.overlay = Some(Overlay::Settings {
            selected: layout_row,
        });

        let text_modern = drawn_text_sized(&mut client, 120, 34);
        assert!(text_modern.contains(t().settings_layout));
        assert!(text_modern.contains(t().layout_modern));

        // Toggle to Classic without touching the user's real config file?
        // We assert the in-memory transition and rendered UI switch to horizontal tabs.
        client.view.layout_mode = client.view.layout_mode.toggle();
        assert_eq!(client.view.layout_mode, LayoutMode::Classic);
        client.view.overlay = None;
        let classic = drawn_text_sized(&mut client, 120, 34);
        assert!(!client.view.sidebar_visible);
        assert!(classic.contains(t().tab_search.trim()));
        assert!(classic.contains(t().tab_favorites.trim()));
    }

    #[tokio::test]
    async fn modern_sidebar_offline_lists_only_offline_categories() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            is_offline: true,
            active_tab: ActiveTab::Downloads,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;
        let text = drawn_text_sized(&mut client, 120, 34);
        assert!(client.view.sidebar_visible);
        assert!(text.contains(t().sidebar_offline));
        assert!(!text.contains(t().sidebar_library));
        assert!(!text.contains(t().sidebar_explore));
        assert_eq!(SidebarItem::all(true).len(), OfflineCategory::ALL.len());
    }

    #[tokio::test]
    async fn command_palette_fuzzy_filters_sections_and_playlists() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            playlists: vec![deezer_core::api::models::PlaylistData {
                playlist_id: "pl-42".into(),
                title: "Symphonic Metal".into(),
                nb_songs: 12,
                author: "Bob".into(),
                collaborative: false,
            }],
            ..DaemonSnapshot::default()
        });

        // Ctrl+P opens the palette (also works in Classic mode).
        client.view.layout_mode = LayoutMode::Classic;
        client.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL));
        assert!(matches!(
            client.view.overlay,
            Some(Overlay::CommandPalette { .. })
        ));
        assert!(client.view.is_text_input_active());

        // Typing "playlist" matches the [PLAYLISTS] group prefix so user playlists show up.
        for ch in "playlist".chars() {
            client.handle_key(KeyEvent::from(KeyCode::Char(ch)));
        }
        let playlist_text = drawn_text_sized(&mut client, 120, 34);
        assert!(playlist_text.contains("Symphonic Metal"));

        // Refining with a second word ("playlist symph") narrows directly to the playlist.
        for ch in " symph".chars() {
            client.handle_key(KeyEvent::from(KeyCode::Char(ch)));
        }
        let text = drawn_text_sized(&mut client, 120, 34);
        assert!(text.contains("Symphonic Metal"));

        // Enter opens the playlist detail modal and closes the palette.
        let action = client.handle_key(KeyEvent::from(KeyCode::Enter));
        assert!(matches!(
            action,
            KeyAction::SendCommand(Command::GetPlaylistDetail { playlist_id })
                if playlist_id == "pl-42"
        ));
        assert!(matches!(
            client.view.overlay,
            Some(Overlay::PlaylistDetail { .. })
        ));
    }

    #[tokio::test]
    async fn waiting_list_docks_on_wide_modern_and_uses_modal_when_narrow() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Favorites,
            queue: vec![test_track("1"), test_track("2")],
            queue_index: 0,
            current_track: Some(test_track("1")),
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;

        // Wide screen (>= 125 cols): `w` docks the queue panel on the right.
        let _ = drawn_text_sized(&mut client, 140, 34);
        client.handle_key(KeyEvent::from(KeyCode::Char('w')));
        assert!(client.view.queue_docked);
        assert!(client.view.overlay.is_none());
        let wide = drawn_text_sized(&mut client, 140, 34);
        assert!(client.view.queue_visible);
        assert!(wide.contains("Title 2"));

        // Tab focuses the docked queue; Down + Enter plays track 1.
        client.handle_key(KeyEvent::from(KeyCode::Tab));
        assert!(client.view.queue_focused);
        client.handle_key(KeyEvent::from(KeyCode::Down));
        let action = client.handle_key(KeyEvent::from(KeyCode::Enter));
        assert!(matches!(
            action,
            KeyAction::SendCommand(Command::PlayFromQueue { index: 1 })
        ));

        // Pressing `w` again closes the docked queue.
        client.handle_key(KeyEvent::from(KeyCode::Char('w')));
        assert!(!client.view.queue_docked);
        assert!(!client.view.queue_focused);

        // Narrow screen (< 125 cols): `w` opens the modal WaitingList overlay.
        let _ = drawn_text_sized(&mut client, 100, 34);
        client.handle_key(KeyEvent::from(KeyCode::Char('w')));
        assert!(!client.view.queue_docked);
        assert!(matches!(
            client.view.overlay,
            Some(Overlay::WaitingList { .. })
        ));
    }

    #[tokio::test]
    async fn modern_search_shows_all_sub_sections_even_on_narrow_screen() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            search_display: vec![DisplayItem::from_track(&test_track("1"))],
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;

        let narrow = drawn_text_sized(&mut client, 72, 24);
        let s = t();
        for cat in SearchCategory::ALL {
            let label = s.search_category_label(cat);
            assert!(
                narrow.contains(label),
                "missing search sub-section {label:?} on narrow screen:\n{narrow}"
            );
        }
    }

    #[tokio::test]
    async fn entering_empty_search_autofocuses_input_and_empty_submit_clears_results() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Favorites,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;

        // Switching into an empty Search via sidebar focuses the search input immediately.
        let _ = client.activate_sidebar_item(SidebarItem::Search);
        assert_eq!(client.view.input_mode, InputMode::Typing);

        // Once results exist, re-entering Search stays in Normal mode.
        client.view.input_mode = InputMode::Normal;
        client.view.active_tab = ActiveTab::Search;
        client.view.search_display = vec![DisplayItem::from_track(&test_track("1"))];
        let _ = client.activate_sidebar_item(SidebarItem::Search);
        assert_eq!(client.view.input_mode, InputMode::Normal);

        // Clearing the input and pressing Enter clears the displayed results and
        // notifies the daemon with an empty Search command.
        client.view.input_mode = InputMode::Typing;
        client.view.search_input = "nightwish".into();
        // Focusing search with `/` must preserve existing text.
        client.view.input_mode = InputMode::Normal;
        client.handle_key(KeyEvent::from(KeyCode::Char('/')));
        assert_eq!(client.view.input_mode, InputMode::Typing);
        assert_eq!(client.view.search_input, "nightwish");

        client.view.search_input.clear();
        let action = client.handle_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(client.view.input_mode, InputMode::Normal);
        assert!(client.view.search_display.is_empty());
        assert!(matches!(
            action,
            KeyAction::SendCommand(Command::Search { query }) if query.is_empty()
        ));
    }

    #[tokio::test]
    async fn narrow_drawer_uses_unique_mnemonics_and_suppresses_global_shortcuts() {
        for is_offline in [false, true] {
            let accels = crate::ui::sidebar::drawer_accelerators(is_offline);
            let keys: std::collections::HashSet<char> = accels.iter().map(|&(_, k, _)| k).collect();
            assert_eq!(
                keys.len(),
                accels.len(),
                "duplicate drawer mnemonic (offline={is_offline})"
            );
        }

        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;
        let _ = drawn_text_sized(&mut client, 80, 24);
        client.handle_key(KeyEvent::from(KeyCode::Tab));
        assert!(crate::ui::sidebar::drawer_mnemonics_active(&client.view));

        // Global shortcuts like `Space` (play/pause) or `?` (help) do NOT fire.
        let space_act = client.handle_key(KeyEvent::from(KeyCode::Char(' ')));
        assert!(matches!(space_act, KeyAction::Continue));
        assert!(client.view.overlay.is_none());
        let help_act = client.handle_key(KeyEvent::from(KeyCode::Char('?')));
        assert!(matches!(help_act, KeyAction::Continue));
        assert!(client.view.overlay.is_none());

        // Pressing a mnemonic jumps directly to that section and closes the drawer.
        let (target_item, key, _) = crate::ui::sidebar::drawer_accelerators(false)
            .into_iter()
            .find(|(item, _, _)| *item == SidebarItem::Favorites(FavoritesCategory::Playlists))
            .unwrap();
        let act = client.handle_key(KeyEvent::from(KeyCode::Char(key)));
        assert!(!client.view.sidebar_drawer_open);
        assert!(!client.view.sidebar_focused);
        let (want_tab, want_cat) = target_item.to_tab_and_category();
        assert!(matches!(
            act,
            KeyAction::MultiCommand(cmds)
                if matches!(
                    cmds.as_slice(),
                    [Command::SetTab { tab }, Command::SetCategory { index }]
                        if *tab == want_tab && Some(*index) == want_cat
                )
        ));
    }

    #[tokio::test]
    async fn alt_backspace_clears_inputs_and_filter_focus_preserves_text() {
        let alt_bs = || KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT);

        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Search,
            ..DaemonSnapshot::default()
        });

        // Search: Alt+Backspace clears entire query.
        client.view.input_mode = InputMode::Typing;
        client.view.search_input = "nightwish".into();
        client.handle_key(alt_bs());
        assert!(client.view.search_input.is_empty());

        // Favorites filter: `/` keeps existing text, Alt+Backspace clears it.
        client.view.input_mode = InputMode::Normal;
        client.view.active_tab = ActiveTab::Favorites;
        client.view.favorites_filter_input = "metal".into();
        client.handle_key(KeyEvent::from(KeyCode::Char('/')));
        assert!(client.view.favorites_filter_typing);
        assert_eq!(client.view.favorites_filter_input, "metal");
        client.handle_key(alt_bs());
        assert!(client.view.favorites_filter_input.is_empty());
        client.handle_key(KeyEvent::from(KeyCode::Esc));
        assert!(!client.view.favorites_filter_typing);

        // Downloads filter: `/` and Esc keep existing text, Alt+Backspace clears it.
        client.view.active_tab = ActiveTab::Downloads;
        client.view.offline_filter_input = "flac".into();
        client.handle_key(KeyEvent::from(KeyCode::Char('/')));
        assert!(client.view.offline_filter_typing);
        assert_eq!(client.view.offline_filter_input, "flac");
        client.handle_key(KeyEvent::from(KeyCode::Esc));
        assert_eq!(client.view.offline_filter_input, "flac");
        client.handle_key(KeyEvent::from(KeyCode::Char('/')));
        client.handle_key(alt_bs());
        assert!(client.view.offline_filter_input.is_empty());
        client.handle_key(KeyEvent::from(KeyCode::Esc));

        // Command palette: Alt+Backspace clears query.
        client.view.overlay = Some(Overlay::CommandPalette {
            query: "playlist".into(),
            selected: 2,
        });
        client.handle_key(alt_bs());
        assert!(matches!(
            &client.view.overlay,
            Some(Overlay::CommandPalette { query, selected })
                if query.is_empty() && *selected == 0
        ));
    }

    #[tokio::test]
    async fn christmas_snow_renders_only_in_center_during_december_and_toggles_in_settings() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Favorites,
            ..DaemonSnapshot::default()
        });
        client.view.layout_mode = LayoutMode::Modern;
        client.view.snow_season = true;
        client.view.christmas_snow = true;

        // Render and verify snow appears in the central area, NEVER in the sidebar or player bar.
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(120, 34)).unwrap();
        terminal
            .draw(|frame| ui::draw(frame, &mut client.view))
            .unwrap();
        let buf = terminal.backend().buffer();
        let is_flake = |s: &str| matches!(s, "·" | "•" | "❄" | "*");
        let center_flakes = (0..30_u16)
            .flat_map(|y| (ui::sidebar::SIDEBAR_WIDTH..120).map(move |x| buf[(x, y)].symbol()))
            .filter(|&s| is_flake(s))
            .count();
        let sidebar_flakes = (0..30_u16)
            .flat_map(|y| (0..ui::sidebar::SIDEBAR_WIDTH).map(move |x| buf[(x, y)].symbol()))
            .filter(|&s| is_flake(s))
            .count();
        let player_flakes = (30..34_u16)
            .flat_map(|y| (0..120).map(move |x| buf[(x, y)].symbol()))
            .filter(|&s| is_flake(s))
            .count();
        assert!(center_flakes > 0, "expected snowflakes in central panel");
        assert_eq!(sidebar_flakes, 0, "no snow in sidebar");
        assert_eq!(player_flakes, 0, "no snow in player bar");

        // In December, Settings shows the Christmas snow toggle.
        client.view.overlay = Some(Overlay::Settings { selected: 0 });
        let settings_dec = drawn_text_sized(&mut client, 120, 34);
        assert!(settings_dec.contains(t().settings_christmas_snow));

        // Disabling it stops rendering snow.
        client.view.christmas_snow = false;
        assert!(!client.view.is_snow_active());

        // Outside December (e.g. Jan 1): effect is off and hidden from Settings.
        client.view.christmas_snow = true;
        client.view.snow_season = false;
        assert!(!client.view.is_snow_active());
        let settings_jan = drawn_text_sized(&mut client, 120, 34);
        assert!(!settings_jan.contains(t().settings_christmas_snow));
    }

    #[tokio::test]
    async fn theme_picker_navigation_wraps_circularly() {
        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            ..DaemonSnapshot::default()
        });
        let last = ThemeId::ALL.len() - 1;
        client.view.overlay = Some(Overlay::ThemePicker { selected: last });

        // Down on the last theme wraps around to index 0.
        client.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert!(matches!(
            client.view.overlay,
            Some(Overlay::ThemePicker { selected: 0 })
        ));
        assert_eq!(Theme::current(), ThemeId::ALL[0]);

        // Up on index 0 wraps around to the last theme.
        client.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert!(matches!(
            client.view.overlay,
            Some(Overlay::ThemePicker { selected }) if selected == last
        ));
        assert_eq!(Theme::current(), ThemeId::ALL[last]);
    }

    #[tokio::test]
    async fn custom_actions_only_accept_digits_1_to_9_and_do_not_shadow_builtins() {
        use deezer_core::api::models::{AlbumData, AlbumDetail, PlaylistDetail};
        use deezer_core::config::CustomActionCommand;

        let track = TrackData {
            track_id: "101".into(),
            title: "Around the World".into(),
            artist: "Daft Punk".into(),
            artist_id: Some("27".into()),
            album: "Homework".into(),
            duration: "429".into(),
            album_picture: String::new(),
            album_id: Some("302127".into()),
            track_token: None,
            md5_origin: String::new(),
            fallback: None,
            direct_stream_url: None,
            date_add: 0,
        };

        let mut client = test_client(&DaemonSnapshot {
            screen: Screen::Main,
            active_tab: ActiveTab::Explore,
            explore_category: ExploreCategory::Discovery,
            current_track: Some(track.clone()),
            new_releases: vec![AlbumData {
                album_id: "555".into(),
                title: "Random Access Memories".into(),
                artist: "Daft Punk".into(),
                nb_tracks: 13,
                release_date: "2013-05-17".into(),
                nb_fan: 1000,
            }],
            ..DaemonSnapshot::default()
        });

        let mut raw = std::collections::BTreeMap::new();
        raw.insert(
            "1".into(),
            CustomActionCommand::Args(vec!["echo".into(), "{url}".into()]),
        );
        raw.insert(
            "o".into(),
            CustomActionCommand::Shell("echo should-be-ignored".into()),
        );
        raw.insert(
            "0".into(),
            CustomActionCommand::Shell("echo should-be-ignored".into()),
        );
        client.view.custom_actions = crate::custom_actions::filter_valid_actions(raw);

        // Only "1" survives filtering
        assert!(client.lookup_custom_action('1', KeyModifiers::NONE).is_some());
        assert!(client.lookup_custom_action('o', KeyModifiers::NONE).is_none());
        assert!(client.lookup_custom_action('0', KeyModifiers::NONE).is_none());
        assert!(client.lookup_custom_action('1', KeyModifiers::CONTROL).is_none());

        // Explore > Discovery targets the selected new release album
        let target = client.focused_action_target().unwrap();
        assert_eq!(target.kind, "album");
        assert_eq!(target.id, "555");

        // Album detail targets focused track, or album when left panel is focused
        client.view.album_detail = Some(AlbumDetail {
            album_id: "302127".into(),
            title: "Homework".into(),
            artist: "Daft Punk".into(),
            nb_tracks: 1,
            release_date: "1997-01-20".into(),
            cover_url: String::new(),
            label: String::new(),
            tracks: vec![track.clone()],
        });
        client.view.overlay = Some(Overlay::AlbumDetail { from_artist: false });
        client.view.album_detail_selected = 0;
        client.view.album_detail_left_focused = false;
        assert_eq!(client.focused_action_target().unwrap().kind, "track");
        client.view.album_detail_left_focused = true;
        assert_eq!(client.focused_action_target().unwrap().kind, "album");

        // Built-in `o` still cycles playlist sort and is never shadowed
        client.view.playlist_detail = Some(PlaylistDetail {
            playlist_id: "777".into(),
            title: "My Mix".into(),
            creator: "Bob".into(),
            nb_tracks: 1,
            tracks: vec![track.clone()],
        });
        client.view.overlay = Some(Overlay::PlaylistDetail { selected: 0 });
        let before = client.view.playlist_detail_sort;
        client.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));
        assert_ne!(client.view.playlist_detail_sort, before);

        // Pressing `1` while typing in Search inserts '1' rather than triggering the action
        client.view.overlay = None;
        client.view.active_tab = ActiveTab::Search;
        client.view.input_mode = InputMode::Typing;
        client.view.toast = None;
        client.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        assert_eq!(client.view.search_input, "1");
        assert!(client.view.toast.is_none());

        // Help overlay lists configured custom actions
        client.view.input_mode = InputMode::Normal;
        client.view.overlay = Some(Overlay::Help { scroll: 0 });
        let help_text = drawn_text_sized(&mut client, 100, 60);
        assert!(help_text.contains("Custom actions"));
        assert!(help_text.contains("echo {url}"));
    }
}
