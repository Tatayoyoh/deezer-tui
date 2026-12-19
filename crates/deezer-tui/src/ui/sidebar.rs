use std::collections::HashSet;

use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui_image::{Resize, StatefulImage};

use crate::client::{ClickTarget, ViewState};
use crate::i18n::t;
use crate::protocol::{ActiveTab, ExploreCategory, FavoritesCategory, OfflineCategory};
use crate::theme::Theme;
use crate::ui::common;

/// Width in columns of the vertical sidebar in Modern layout.
pub const SIDEBAR_WIDTH: u16 = 25;

/// Minimum terminal width required to show the vertical sidebar automatically.
/// Below this threshold, Modern layout falls back to full-width + breadcrumb.
pub const SIDEBAR_MIN_TERMINAL_WIDTH: u16 = 95;

/// Minimum height (divider + artwork) required to display the sidebar cover thumbnail.
const COVER_MIN_HEIGHT: u16 = 6;
/// Maximum height (divider + artwork) for the sidebar cover thumbnail.
const COVER_MAX_HEIGHT: u16 = 12;

/// Selectable navigation item inside the vertical sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarItem {
    Search,
    Favorites(FavoritesCategory),
    Explore(ExploreCategory),
    Offline(OfflineCategory),
}

impl SidebarItem {
    /// Ordered list of selectable items for the current online/offline state.
    pub fn all(is_offline: bool) -> Vec<Self> {
        if is_offline {
            return OfflineCategory::ALL
                .iter()
                .copied()
                .map(Self::Offline)
                .collect();
        }
        let mut items = Vec::with_capacity(
            1 + FavoritesCategory::ALL.len()
                + ExploreCategory::ALL.len()
                + OfflineCategory::ALL.len(),
        );
        items.push(Self::Search);
        items.extend(FavoritesCategory::ALL.iter().copied().map(Self::Favorites));
        items.extend(ExploreCategory::ALL.iter().copied().map(Self::Explore));
        items.extend(OfflineCategory::ALL.iter().copied().map(Self::Offline));
        items
    }

    /// Currently active sidebar item derived from `view`'s tab and category.
    pub fn active(view: &ViewState) -> Self {
        if view.is_offline {
            return Self::Offline(view.offline_category);
        }
        match view.active_tab {
            ActiveTab::Search => Self::Search,
            ActiveTab::Favorites => Self::Favorites(view.favorites_category),
            ActiveTab::Explore => Self::Explore(view.explore_category),
            ActiveTab::Downloads => Self::Offline(view.offline_category),
        }
    }

    /// Map a sidebar item back to the daemon's `(ActiveTab, Option<category_index>)`.
    pub fn to_tab_and_category(self) -> (ActiveTab, Option<usize>) {
        match self {
            Self::Search => (ActiveTab::Search, None),
            Self::Favorites(cat) => (
                ActiveTab::Favorites,
                FavoritesCategory::ALL.iter().position(|c| *c == cat),
            ),
            Self::Explore(cat) => (
                ActiveTab::Explore,
                ExploreCategory::ALL.iter().position(|c| *c == cat),
            ),
            Self::Offline(cat) => (
                ActiveTab::Downloads,
                OfflineCategory::ALL.iter().position(|c| *c == cat),
            ),
        }
    }

    /// Localized display label for this item.
    pub fn label(self) -> &'static str {
        let s = t();
        match self {
            Self::Search => s.tab_search.trim(),
            Self::Favorites(cat) => s.favorites_category_label(cat),
            Self::Explore(cat) => s.explore_category_label(cat),
            Self::Offline(cat) => s.offline_category_label(cat),
        }
    }
}

/// Whether the temporary drawer is open on a narrow window, enabling single-key
/// underlined mnemonic shortcuts and disabling global shortcuts.
pub fn drawer_mnemonics_active(view: &ViewState) -> bool {
    view.sidebar_drawer_open && view.last_frame_width < SIDEBAR_MIN_TERMINAL_WIDTH
}

/// Fold a Latin character (including accented letters across EN/FR/ES/PT/DE) to
/// its lowercase ASCII base letter for mnemonic matching.
fn fold_ascii_letter(ch: char) -> Option<char> {
    if ch.is_ascii_alphabetic() {
        return Some(ch.to_ascii_lowercase());
    }
    match ch.to_lowercase().next()? {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => Some('a'),
        'ç' => Some('c'),
        'è' | 'é' | 'ê' | 'ë' => Some('e'),
        'ì' | 'í' | 'î' | 'ï' => Some('i'),
        'ñ' => Some('n'),
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' => Some('o'),
        'ù' | 'ú' | 'û' | 'ü' => Some('u'),
        'ý' | 'ÿ' => Some('y'),
        'ß' => Some('s'),
        _ => None,
    }
}

/// Compute a unique single-letter accelerator for every sidebar item in the
/// current locale. Returns `(item, key, char_index_in_label)`.
pub fn drawer_accelerators(is_offline: bool) -> Vec<(SidebarItem, char, Option<usize>)> {
    let items = SidebarItem::all(is_offline);
    let mut used = HashSet::with_capacity(items.len());
    let mut result = Vec::with_capacity(items.len());

    for item in items {
        let label = item.label();
        let mut found = None;
        for (char_idx, ch) in label.chars().enumerate() {
            if let Some(base) = fold_ascii_letter(ch) {
                if used.insert(base) {
                    found = Some((base, Some(char_idx)));
                    break;
                }
            }
        }
        let (key, pos) = found.unwrap_or_else(|| {
            let fallback = ('a'..='z')
                .chain('1'..='9')
                .find(|c| used.insert(*c))
                .unwrap_or('?');
            (fallback, None)
        });
        result.push((item, key, pos));
    }

    result
}

/// Look up the sidebar item matching a typed key in the narrow drawer.
pub fn find_by_accelerator(is_offline: bool, ch: char) -> Option<SidebarItem> {
    let target = fold_ascii_letter(ch).or_else(|| ch.is_ascii_digit().then_some(ch))?;
    drawer_accelerators(is_offline)
        .into_iter()
        .find(|&(_, key, _)| key == target)
        .map(|(item, _, _)| item)
}

/// Whether the vertical sidebar should currently be rendered.
pub fn is_visible(view: &ViewState, area: Rect) -> bool {
    view.layout_mode.is_modern()
        && !view.sidebar_collapsed
        && area.width >= SIDEBAR_MIN_TERMINAL_WIDTH
}

/// A single visual row inside the sidebar navigation list.
enum SidebarRow {
    Spacer,
    Header(&'static str),
    Item { item: SidebarItem, index: usize },
}

fn build_rows(is_offline: bool) -> Vec<SidebarRow> {
    let s = t();
    let mut rows = Vec::with_capacity(24);
    let mut idx = 0;

    if !is_offline {
        rows.push(SidebarRow::Item {
            item: SidebarItem::Search,
            index: idx,
        });
        idx += 1;

        rows.push(SidebarRow::Spacer);
        rows.push(SidebarRow::Header(s.sidebar_library));
        for &cat in &FavoritesCategory::ALL {
            rows.push(SidebarRow::Item {
                item: SidebarItem::Favorites(cat),
                index: idx,
            });
            idx += 1;
        }

        rows.push(SidebarRow::Spacer);
        rows.push(SidebarRow::Header(s.sidebar_explore));
        for &cat in &ExploreCategory::ALL {
            rows.push(SidebarRow::Item {
                item: SidebarItem::Explore(cat),
                index: idx,
            });
            idx += 1;
        }

        rows.push(SidebarRow::Spacer);
    }

    rows.push(SidebarRow::Header(s.sidebar_offline));
    for &cat in &OfflineCategory::ALL {
        rows.push(SidebarRow::Item {
            item: SidebarItem::Offline(cat),
            index: idx,
        });
        idx += 1;
    }

    rows
}

/// Draw the vertical navigation sidebar and optional Now Playing cover card.
pub fn draw(frame: &mut Frame, view: &mut ViewState, area: Rect, dim_cover: bool) {
    draw_inner(frame, view, area, dim_cover, false);
}

fn draw_inner(
    frame: &mut Frame,
    view: &mut ViewState,
    area: Rect,
    dim_cover: bool,
    is_drawer: bool,
) {
    let focused = view.sidebar_focused;
    let bg = if Theme::is_transparent() {
        Color::Reset
    } else {
        Theme::surface()
    };

    let block = Block::default()
        .borders(Borders::RIGHT)
        .border_style(if focused {
            Theme::border_focused()
        } else {
            Theme::border()
        })
        .style(Style::default().bg(bg));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 4 || inner.height < 4 {
        return;
    }

    let nav_rows = build_rows(view.is_offline).len() as u16;
    let spare = inner.height.saturating_sub(2 + nav_rows);
    let cover_h = if view.current_track.is_some() && spare >= COVER_MIN_HEIGHT && inner.width >= 10
    {
        spare.clamp(COVER_MIN_HEIGHT, COVER_MAX_HEIGHT)
    } else {
        0
    };

    let chunks = if cover_h > 0 {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2),       // Brand header + divider
                Constraint::Min(4),          // Navigation tree
                Constraint::Length(cover_h), // Now playing cover thumbnail
            ])
            .split(inner)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2), // Brand header + divider
                Constraint::Min(4),    // Navigation tree
            ])
            .split(inner)
    };

    let show_mnemonics = is_drawer && view.last_frame_width < SIDEBAR_MIN_TERMINAL_WIDTH;
    draw_brand_header(frame, view, chunks[0], bg, is_drawer);
    draw_nav_tree(frame, view, chunks[1], bg, show_mnemonics);

    if cover_h > 0 {
        draw_now_playing_card(frame, view, chunks[2], bg, dim_cover);
    }
}

fn draw_brand_header(frame: &mut Frame, view: &ViewState, area: Rect, bg: Color, is_drawer: bool) {
    let header_row = Rect { height: 1, ..area };
    let hint = if is_drawer { "Tab" } else { "^B" };
    let title = " ◆ deezer-tui";
    let used = title.chars().count() + hint.len() + 1;
    let pad = (area.width as usize).saturating_sub(used);

    let line = Line::from(vec![
        Span::styled(
            " ◆ ",
            Style::default()
                .fg(Theme::primary())
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "deezer-tui",
            Style::default()
                .fg(Theme::text_color())
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ".repeat(pad), Style::default().bg(bg)),
        Span::styled(hint, Theme::shortcut_key().bg(bg)),
        Span::styled(" ", Style::default().bg(bg)),
    ]);
    frame.render_widget(Paragraph::new(line), header_row);
    view.record_click(header_row, ClickTarget::ToggleSidebar);

    if area.height >= 2 {
        let sep_area = Rect {
            y: area.y + 1,
            height: 1,
            ..area
        };
        let sep = "─".repeat(area.width as usize);
        frame.render_widget(
            Paragraph::new(Span::styled(sep, Theme::border().bg(bg))),
            sep_area,
        );
    }
}

fn draw_nav_tree(frame: &mut Frame, view: &ViewState, area: Rect, bg: Color, show_mnemonics: bool) {
    let rows = build_rows(view.is_offline);
    let active = SidebarItem::active(view);
    let focused = view.sidebar_focused;
    let visible_h = area.height as usize;
    let accels = if show_mnemonics {
        drawer_accelerators(view.is_offline)
    } else {
        Vec::new()
    };

    // Keep the cursor (when focused) or the active item inside the viewport.
    let anchor_row = rows
        .iter()
        .position(|row| match row {
            SidebarRow::Item { item, index } => {
                if focused {
                    *index == view.sidebar_selected
                } else {
                    *item == active
                }
            }
            _ => false,
        })
        .unwrap_or(0);

    let max_offset = rows.len().saturating_sub(visible_h);
    let offset = if visible_h == 0 {
        0
    } else if anchor_row >= visible_h {
        (anchor_row + 2).saturating_sub(visible_h).min(max_offset)
    } else {
        0
    };

    let (list_area, sb_track) = common::split_list_scrollbar(area, 0, rows.len());
    let width = list_area.width as usize;
    for (vis_idx, row) in rows.iter().skip(offset).take(visible_h).enumerate() {
        let row_rect = Rect {
            x: list_area.x,
            y: list_area.y + vis_idx as u16,
            width: list_area.width,
            height: 1,
        };
        match row {
            SidebarRow::Spacer => {}
            SidebarRow::Header(title) => {
                let line = Line::from(Span::styled(
                    format!(" {title}"),
                    Theme::dim().bg(bg).add_modifier(Modifier::BOLD),
                ));
                frame.render_widget(Paragraph::new(line), row_rect);
            }
            SidebarRow::Item { item, index } => {
                let is_active = *item == active;
                let is_cursor = focused && *index == view.sidebar_selected;
                let label = item.label();
                let accel = accels.get(*index).map(|&(_, k, pos)| (k, pos));

                let line = if is_cursor {
                    let prefix = if is_active { " ▸● " } else { " ▸  " };
                    styled_nav_line(
                        prefix,
                        label,
                        width,
                        Theme::highlight(),
                        Theme::highlight().add_modifier(Modifier::UNDERLINED),
                        accel,
                    )
                } else if is_active {
                    let base = Style::default()
                        .fg(Theme::primary())
                        .bg(bg)
                        .add_modifier(Modifier::BOLD);
                    let mut spans = vec![Span::styled("┃", base)];
                    spans.extend(
                        styled_nav_line(
                            " ● ",
                            label,
                            width.saturating_sub(1),
                            base,
                            Theme::shortcut_key().bg(bg),
                            accel,
                        )
                        .spans,
                    );
                    Line::from(spans)
                } else {
                    styled_nav_line(
                        "    ",
                        label,
                        width,
                        Theme::text().bg(bg),
                        Theme::shortcut_key().bg(bg),
                        accel,
                    )
                };

                frame.render_widget(Paragraph::new(line), row_rect);
                view.record_click(row_rect, ClickTarget::SidebarItem(*item));
            }
        }
    }

    if let Some(track) = sb_track {
        common::draw_list_scrollbar(frame, track, offset, rows.len());
    }
}

/// Build a single sidebar item line, optionally highlighting and underlining
/// its mnemonic accelerator character.
fn styled_nav_line(
    prefix: &str,
    label: &str,
    width: usize,
    base: Style,
    accel_style: Style,
    accel: Option<(char, Option<usize>)>,
) -> Line<'static> {
    let prefix_len = prefix.chars().count();
    let max_label = width.saturating_sub(prefix_len);
    let mut spans = vec![Span::styled(prefix.to_string(), base)];

    match accel {
        Some((_, Some(idx))) if idx < max_label => {
            let chars: Vec<char> = label.chars().take(max_label).collect();
            let before: String = chars[..idx].iter().collect();
            let key_ch: String = chars[idx..=idx].iter().collect();
            let after: String = chars[idx + 1..].iter().collect();
            let used = prefix_len + chars.len();
            if !before.is_empty() {
                spans.push(Span::styled(before, base));
            }
            spans.push(Span::styled(key_ch, accel_style));
            if !after.is_empty() {
                spans.push(Span::styled(after, base));
            }
            let pad = width.saturating_sub(used);
            if pad > 0 {
                spans.push(Span::styled(" ".repeat(pad), base));
            }
        }
        Some((ch, None)) if max_label >= 4 => {
            let tag = ch.to_ascii_uppercase().to_string();
            let rest: String = label.chars().take(max_label.saturating_sub(3)).collect();
            let used = prefix_len + 3 + rest.chars().count();
            spans.push(Span::styled(tag, accel_style));
            spans.push(Span::styled(format!("  {rest}"), base));
            let pad = width.saturating_sub(used);
            if pad > 0 {
                spans.push(Span::styled(" ".repeat(pad), base));
            }
        }
        _ => {
            let text: String = label.chars().take(max_label).collect();
            let pad = width.saturating_sub(prefix_len + text.chars().count());
            spans.push(Span::styled(format!("{text}{}", " ".repeat(pad)), base));
        }
    }

    Line::from(spans)
}

fn draw_now_playing_card(
    frame: &mut Frame,
    view: &mut ViewState,
    area: Rect,
    bg: Color,
    dim_cover: bool,
) {
    if view.current_track.is_none() {
        return;
    }

    let sep_area = Rect { height: 1, ..area };
    frame.render_widget(
        Paragraph::new(Span::styled(
            "─".repeat(area.width as usize),
            Theme::border().bg(bg),
        )),
        sep_area,
    );

    let body = Rect {
        x: area.x + 1,
        y: area.y + 1,
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(1),
    };
    if body.width < 6 || body.height < 3 {
        return;
    }

    // Terminal cells are roughly 1:2 (width:height), so a square cover is ~2*h cols wide.
    let art_h = body.height;
    let art_w = (art_h * 2).min(body.width);
    let art_area = Rect {
        x: body.x + (body.width.saturating_sub(art_w)) / 2,
        y: body.y,
        width: art_w,
        height: art_h,
    };

    if dim_cover {
        draw_mini_art_placeholder(frame, art_area, bg);
    } else if let Some(ref mut proto) = view.now_playing_cover {
        let image_widget = StatefulImage::<ratatui_image::protocol::StatefulProtocol>::default();
        frame.render_stateful_widget(image_widget, art_area, proto);
        let sized = proto.size_for(Resize::Fit(None), art_area);
        view.now_playing_cover_area = Some(Rect {
            x: art_area.x,
            y: art_area.y,
            width: sized.width,
            height: sized.height,
        });
    } else {
        draw_mini_art_placeholder(frame, art_area, bg);
    }

    view.record_click(art_area, ClickTarget::CurrentTrack);
}

fn draw_mini_art_placeholder(frame: &mut Frame, area: Rect, bg: Color) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Theme::border())
        .style(Style::default().bg(bg));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width >= 2 && inner.height >= 1 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "♪♫",
                Style::default().fg(Theme::primary()).bg(bg),
            ))
            .alignment(Alignment::Center),
            inner,
        );
    }
}

/// Draw the sidebar as a floating drawer overlay on top of content (used in
/// Modern mode when `Tab` is pressed on a narrow screen or while collapsed).
pub fn draw_drawer(frame: &mut Frame, view: &mut ViewState, area: Rect, dim_cover: bool) {
    let drawer_w = SIDEBAR_WIDTH
        .min(area.width.saturating_sub(2))
        .max(16)
        .min(area.width);
    let drawer_area = Rect {
        x: area.x,
        y: area.y,
        width: drawer_w,
        height: area.height,
    };

    // Dim the entire background (including the player bar) like modals to make
    // the temporary drawer stand out, unless a modal on top will dim it itself.
    if !dim_cover {
        crate::ui::popup::dim_area(frame, area, None);
    }

    // Only the drawer is clickable while it sits on top; clicking outside closes it.
    view.clear_click_areas();
    view.record_modal(drawer_area);

    frame.render_widget(ratatui::widgets::Clear, drawer_area);
    draw_inner(frame, view, drawer_area, dim_cover, true);
}

/// Draw the compact 1-line breadcrumb bar used in Modern mode when the sidebar
/// is collapsed (`Ctrl+B`) or when the terminal is narrower than
/// [`SIDEBAR_MIN_TERMINAL_WIDTH`].
pub fn draw_breadcrumb(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();
    let block = Block::default()
        .borders(Borders::BOTTOM)
        .border_style(Theme::border());

    let tab_label = if view.is_offline {
        s.tab_offline_downloads.trim()
    } else {
        match view.active_tab {
            ActiveTab::Search => s.tab_search.trim(),
            ActiveTab::Favorites => s.tab_favorites.trim(),
            ActiveTab::Explore => s.tab_explore.trim(),
            ActiveTab::Downloads => s.tab_offline.trim(),
        }
    };
    let show_sub = area.width >= SIDEBAR_MIN_TERMINAL_WIDTH;
    let sub_label = if !show_sub {
        None
    } else if view.is_offline {
        Some(s.offline_category_label(view.offline_category))
    } else {
        match view.active_tab {
            ActiveTab::Search => Some(s.search_category_label(view.search_category)),
            ActiveTab::Favorites => Some(s.favorites_category_label(view.favorites_category)),
            ActiveTab::Explore => Some(s.explore_category_label(view.explore_category)),
            ActiveTab::Downloads => Some(s.offline_category_label(view.offline_category)),
        }
    };

    let tab_style = if sub_label.is_some() {
        Theme::dim()
    } else {
        Style::default()
            .fg(Theme::text_color())
            .add_modifier(Modifier::BOLD)
    };
    let mut spans = vec![
        Span::styled(
            " ♪ ",
            Style::default()
                .fg(Theme::primary())
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(tab_label, tab_style),
    ];
    if let Some(sub) = sub_label {
        spans.push(Span::styled(" › ", Theme::dim()));
        spans.push(Span::styled(
            sub,
            Style::default()
                .fg(Theme::text_color())
                .add_modifier(Modifier::BOLD),
        ));
    }

    let left_line = Line::from(spans);
    let left_width = (left_line.width() as u16).min(area.width);
    frame.render_widget(Paragraph::new(left_line).block(block), area);

    view.record_click(
        Rect {
            width: left_width,
            height: 1,
            ..area
        },
        ClickTarget::ToggleSidebar,
    );

    // Right hint
    if view.is_offline {
        let text = s.offline_indicator;
        let w = text.chars().count() as u16;
        if area.width > w {
            let hint_area = Rect {
                x: area.x + area.width - w,
                y: area.y,
                width: w,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    text,
                    Style::default()
                        .fg(Theme::secondary())
                        .add_modifier(Modifier::BOLD),
                )),
                hint_area,
            );
        }
    } else {
        let hint_line = Line::from(vec![
            Span::styled("Tab", Theme::shortcut_key()),
            Span::styled(format!(" {} ", s.help_toggle_sidebar), Theme::dim()),
        ]);
        let w = (hint_line.width() as u16).min(area.width.saturating_sub(left_width));
        if w > 0 {
            let hint_area = Rect {
                x: area.x + area.width - w,
                y: area.y,
                width: w,
                height: 1,
            };
            frame.render_widget(Paragraph::new(hint_line), hint_area);
            view.record_click(hint_area, ClickTarget::ToggleSidebar);
        }
    }
}
