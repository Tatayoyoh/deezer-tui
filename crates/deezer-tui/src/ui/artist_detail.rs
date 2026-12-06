use ratatui::prelude::*;
use ratatui::widgets::{
    Block, Borders, Cell, Paragraph, Row, Scrollbar, ScrollbarOrientation, ScrollbarState, Table,
    Tabs, Wrap,
};
use ratatui_image::{Resize, StatefulImage};

use deezer_core::api::models::{ArtistAlbumEntry, ArtistDetail, ArtistSubTab, SimilarArtistEntry};

use crate::client::{ClickTarget, RowsKind, ViewState};
use crate::i18n::t;
use crate::theme::Theme;
use crate::ui::common;
use crate::ui::common::{heart_style, shortcut_hint, track_status, STATUS_WIDTH};

/// Draw the artist detail overlay (replaces the content area).
pub fn draw(frame: &mut Frame, view: &mut ViewState, area: Rect, as_background: bool) {
    let s = t();
    if view.artist_detail_loading {
        let loading = Paragraph::new(Span::styled(s.loading_artist, Theme::dim()))
            .alignment(Alignment::Center);
        frame.render_widget(loading, area);
        return;
    }

    let Some(ref detail) = view.artist_detail else {
        let msg = Paragraph::new(Span::styled(s.no_artist_loaded, Theme::dim()))
            .alignment(Alignment::Center);
        frame.render_widget(msg, area);
        return;
    };

    // Two columns: 40% info (max 90) | rest content
    let left_w = (area.width * 40 / 100).min(52);
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(left_w), Constraint::Min(0)])
        .split(area);

    let detail = detail.clone();
    view.record_click(columns[0], ClickTarget::DetailLeftPanel);
    draw_artist_info(frame, &detail, view, columns[0], as_background);
    // Auto-switch focus to right if left column lost its scrollbar (e.g. on resize)
    if !view.artist_detail_left_scrollable && view.artist_detail_left_focused {
        view.artist_detail_left_focused = false;
    }
    draw_right_panel(frame, &detail, view, columns[1]);
}

/// Draw the left column: artist art + metadata.
fn draw_artist_info(
    frame: &mut Frame,
    detail: &ArtistDetail,
    view: &mut ViewState,
    area: Rect,
    as_background: bool,
) {
    let s = t();
    let focused = view.artist_detail_left_focused;
    let block = Block::default()
        .borders(Borders::RIGHT)
        .border_style(if focused {
            Theme::border_focused()
        } else {
            Theme::border()
        })
        .padding(ratatui::widgets::Padding::new(2, 2, 1, 1));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Image grows with available height but is capped to avoid pushing metadata too far down
    let image_h = inner.height.saturating_sub(5).clamp(8, 24);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(image_h), // Artist art (adaptive)
            Constraint::Length(1),       // Spacer
            Constraint::Min(4),          // Metadata
        ])
        .split(inner);

    // Artist art: real image or placeholder. Record the actual image sub-rect
    // (not the letterbox padding) so overlays skip only it when dimming.
    // As a background under a full modal, use the placeholder (dimmable) so the
    // page dims uniformly — the real image can't be dimmed.
    view.cover_image_area = if as_background {
        draw_artist_art(frame, chunks[0]);
        None
    } else if let Some(ref mut proto) = view.cover_image {
        let image_widget = StatefulImage::<ratatui_image::protocol::StatefulProtocol>::default();
        frame.render_stateful_widget(image_widget, chunks[0], proto);
        // size_for gives the image size at origin; offset it onto chunks[0]
        // (the image is drawn top-left, padding sits below it).
        let sized = proto.size_for(Resize::Fit(None), chunks[0]);
        Some(Rect {
            x: chunks[0].x,
            y: chunks[0].y,
            width: sized.width,
            height: sized.height,
        })
    } else {
        draw_artist_art(frame, chunks[0]);
        None
    };

    // Artist metadata with scrollbar
    let meta_area = chunks[2];
    let scroll = view.artist_detail_left_scroll;
    let vim_keys = view.vim_keys;
    let content_lines = artist_metadata_line_count(vim_keys);
    let visible_lines = meta_area.height;

    let label_style = Style::default().fg(Theme::text_dim_color());
    let value_style = Theme::text();
    let title_style = Style::default()
        .fg(Theme::primary())
        .add_modifier(Modifier::BOLD);

    let mut name = vec![Span::styled(&detail.name, title_style)];
    if view.is_artist_favorite(&detail.artist_id) {
        name.push(Span::styled(" ♥", heart_style()));
    }
    let mut lines = vec![Line::from(name), Line::from("")];
    lines.push(Line::from(vec![
        Span::styled(s.fans_label, label_style),
        Span::styled(format_fans(detail.nb_fan), value_style),
    ]));
    lines.push(Line::from(""));
    lines.push(shortcut_hint(s.esc_back));
    lines.push(shortcut_hint(s.enter_play_track));
    lines.push(shortcut_hint("←/→  Switch tab"));
    if !vim_keys {
        lines.push(Line::from(vec![
            Span::styled("l", Theme::shortcut_key()),
            Span::styled(s.hint_favorite_selection, Theme::dim()),
        ]));
    }
    lines.push(Line::from(vec![
        Span::styled("Ctrl+L", Theme::shortcut_key()),
        Span::styled(s.hint_favorite_artist, Theme::dim()),
    ]));

    view.artist_detail_left_scrollable = content_lines > visible_lines;

    if content_lines > visible_lines {
        let max_scroll = content_lines.saturating_sub(visible_lines);
        view.artist_detail_left_scroll = scroll.min(max_scroll);
        let scroll = view.artist_detail_left_scroll;

        let text_area = Rect {
            width: meta_area.width.saturating_sub(1),
            ..meta_area
        };
        let paragraph = Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .scroll((scroll, 0));
        frame.render_widget(paragraph, text_area);

        // thumb = 1/4 of track: content_length=4, viewport=1 → ratio 1/4
        let thumb_pos = if max_scroll > 0 {
            (scroll as usize * 3) / max_scroll as usize
        } else {
            0
        };
        let mut sb_state = ScrollbarState::new(4)
            .viewport_content_length(1)
            .position(thumb_pos);
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight).thumb_style(Theme::dim()),
            meta_area,
            &mut sb_state,
        );
    } else {
        view.artist_detail_left_scroll = 0;
        let paragraph = Paragraph::new(lines).wrap(Wrap { trim: true });
        frame.render_widget(paragraph, meta_area);
    }
}

/// Estimate number of lines rendered by artist metadata.
fn artist_metadata_line_count(vim_keys: bool) -> u16 {
    // name + blank + fans + blank + esc_back + enter_play + switch_tab
    // + like_artist, + like_focused without vim keys
    if vim_keys {
        8
    } else {
        9
    }
}

/// Draw a placeholder artist image using Unicode block characters.
fn draw_artist_art(frame: &mut Frame, area: Rect) {
    let width = area.width;
    let height = area.height;

    // Align art to the left
    let art_area = Rect::new(area.x, area.y, width, height);

    let primary = Theme::primary();
    let dim_color = Theme::text_dim_color();

    let mut lines = Vec::new();

    // Top border
    let top = "┌".to_string() + &"─".repeat((width - 2) as usize) + "┐";
    lines.push(Line::from(Span::styled(
        top,
        Style::default().fg(dim_color),
    )));

    // Inner area with person icon
    let inner_h = height.saturating_sub(2) as usize;
    let mid = inner_h / 2;

    for i in 0..inner_h {
        let content = if i == mid.saturating_sub(1) {
            format!("│{:^w$}│", "♪", w = (width - 2) as usize)
        } else if i == mid {
            format!("│{:^w$}│", "◉", w = (width - 2) as usize)
        } else if i == mid + 1 {
            format!("│{:^w$}│", "♪", w = (width - 2) as usize)
        } else {
            format!("│{}│", " ".repeat((width - 2) as usize))
        };

        let style = if i >= mid.saturating_sub(1) && i <= mid + 1 {
            Style::default().fg(primary)
        } else {
            Style::default().fg(dim_color)
        };

        lines.push(Line::from(Span::styled(content, style)));
    }

    // Bottom border
    let bottom = "└".to_string() + &"─".repeat((width - 2) as usize) + "┘";
    lines.push(Line::from(Span::styled(
        bottom,
        Style::default().fg(dim_color),
    )));

    let art = Paragraph::new(lines);
    frame.render_widget(art, art_area);
}

/// Draw the right panel: sub-tab bar + content list.
fn draw_right_panel(frame: &mut Frame, detail: &ArtistDetail, view: &ViewState, area: Rect) {
    let s = t();

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2), // Sub-tab bar
            Constraint::Min(3),    // Content
        ])
        .split(area);

    // Sub-tab bar
    let titles = [
        s.artist_top_tracks,
        s.artist_albums,
        s.artist_lives,
        s.artist_other,
        s.artist_similar,
    ];
    for (i, rect) in common::tab_rects(chunks[0], &titles)
        .into_iter()
        .enumerate()
    {
        view.record_click(rect, ClickTarget::ArtistSubTab(i));
    }
    let tab_titles: Vec<Line> = titles.iter().map(|t| Line::from(*t)).collect();

    let selected_tab = match view.artist_detail_sub_tab {
        ArtistSubTab::TopTracks => 0,
        ArtistSubTab::Albums => 1,
        ArtistSubTab::Lives => 2,
        ArtistSubTab::Other => 3,
        ArtistSubTab::Similar => 4,
    };

    let tab_active_style = if view.artist_detail_left_focused {
        Theme::tab_inactive()
    } else {
        Theme::tab_active()
    };

    let tabs = Tabs::new(tab_titles)
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(Theme::border()),
        )
        .select(selected_tab)
        .style(Theme::tab_inactive())
        .highlight_style(tab_active_style)
        .divider("|");

    frame.render_widget(tabs, chunks[0]);

    // Content based on sub-tab
    match view.artist_detail_sub_tab {
        ArtistSubTab::TopTracks => {
            draw_top_tracks(frame, detail, view, view.artist_detail_selected, chunks[1]);
        }
        ArtistSubTab::Similar => {
            draw_similar_artists(
                frame,
                &detail.similar_artists,
                view,
                view.artist_detail_selected,
                chunks[1],
            );
        }
        other => {
            let albums = detail.albums_for_tab(other);
            let show_type = other == ArtistSubTab::Other;
            draw_album_list(
                frame,
                &albums,
                view,
                view.artist_detail_selected,
                show_type,
                chunks[1],
            );
        }
    }
}

/// Draw the top tracks list.
fn draw_top_tracks(
    frame: &mut Frame,
    detail: &ArtistDetail,
    view: &ViewState,
    selected: usize,
    area: Rect,
) {
    let s = t();
    if detail.top_tracks.is_empty() {
        let msg =
            Paragraph::new(Span::styled(s.no_tracks, Theme::dim())).alignment(Alignment::Center);
        frame.render_widget(msg, area);
        return;
    }

    let header = Row::new(vec![
        Cell::from(Span::raw("")),
        Cell::from(Span::styled(s.header_title, Theme::dim())),
        Cell::from(Span::styled(s.header_album, Theme::dim())),
        Cell::from(Span::styled(s.header_duration, Theme::dim())),
    ])
    .height(1);

    let rows: Vec<Row> = detail
        .top_tracks
        .iter()
        .enumerate()
        .map(|(i, track)| {
            let dur = track.duration_secs();
            let is_fav = view.is_track_favorite(&track.track_id);
            let is_selected = !view.artist_detail_left_focused && i == selected;
            let is_playing = view.is_playing_track(&track.track_id);
            Row::new(vec![
                Cell::from(track_status(is_selected, is_playing, is_fav, view.status)),
                Cell::from(Span::styled(&track.title, Theme::text())),
                Cell::from(Span::styled(
                    &track.album,
                    Style::default().fg(Theme::primary()),
                )),
                Cell::from(Span::styled(
                    format!("{}:{:02}", dur / 60, dur % 60),
                    Theme::dim(),
                )),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(STATUS_WIDTH),
        Constraint::Percentage(50),
        Constraint::Percentage(30),
        Constraint::Length(6),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::NONE)
                .padding(ratatui::widgets::Padding::new(1, 1, 0, 0)),
        )
        .row_highlight_style(Theme::highlight())
        .highlight_symbol("");

    let mut table_state = view.table_state(RowsKind::ArtistDetail, selected);
    frame.render_stateful_widget(table, area, &mut table_state);
    view.record_rows(
        area,
        1, // header (this table has no title line)
        table_state.offset(),
        detail.top_tracks.len(),
        RowsKind::ArtistDetail,
    );
}

/// Draw the album list for Albums/Lives/Other sub-tabs.
fn draw_album_list(
    frame: &mut Frame,
    albums: &[&ArtistAlbumEntry],
    view: &ViewState,
    selected: usize,
    show_type: bool,
    area: Rect,
) {
    let s = t();
    if albums.is_empty() {
        let msg =
            Paragraph::new(Span::styled(s.no_albums, Theme::dim())).alignment(Alignment::Center);
        frame.render_widget(msg, area);
        return;
    }

    let mut header_cells = vec![
        Cell::from(Span::styled("#", Theme::dim())),
        Cell::from(Span::styled(s.header_title, Theme::dim())),
    ];
    if show_type {
        header_cells.push(Cell::from(Span::styled("Type", Theme::dim())));
    }
    header_cells.push(Cell::from(Span::styled(s.date_label.trim(), Theme::dim())));
    header_cells.push(Cell::from(Span::styled(s.header_fans, Theme::dim())));

    let header = Row::new(header_cells).height(1);

    let rows: Vec<Row> = albums
        .iter()
        .enumerate()
        .map(|(i, album)| {
            let mut title = vec![Span::styled(album.title.as_str(), Theme::text())];
            if view.is_album_favorite(&album.album_id) {
                title.push(Span::styled(" ♥", heart_style()));
            }
            let mut cells = vec![
                Cell::from(Span::styled(format!("{:>3}", i + 1), Theme::dim())),
                Cell::from(Line::from(title)),
            ];
            if show_type {
                cells.push(Cell::from(Span::styled(
                    &album.record_type,
                    Style::default().fg(Theme::primary()),
                )));
            }
            cells.push(Cell::from(Span::styled(&album.release_date, Theme::dim())));
            cells.push(Cell::from(Span::styled(
                format_fans(album.fans),
                Theme::dim(),
            )));
            Row::new(cells)
        })
        .collect();

    let widths: Vec<Constraint> = if show_type {
        vec![
            Constraint::Length(4),
            Constraint::Percentage(40),
            Constraint::Length(8),
            Constraint::Length(12),
            Constraint::Length(8),
        ]
    } else {
        vec![
            Constraint::Length(4),
            Constraint::Percentage(50),
            Constraint::Length(12),
            Constraint::Length(8),
        ]
    };

    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::NONE)
                .padding(ratatui::widgets::Padding::new(1, 1, 0, 0)),
        )
        .row_highlight_style(Theme::highlight())
        .highlight_symbol("> ");

    let mut table_state = view.table_state(RowsKind::ArtistDetail, selected);
    frame.render_stateful_widget(table, area, &mut table_state);
    view.record_rows(
        area,
        1, // header (this table has no title line)
        table_state.offset(),
        albums.len(),
        RowsKind::ArtistDetail,
    );
}

/// Draw the similar artists list for the Similar sub-tab.
fn draw_similar_artists(
    frame: &mut Frame,
    artists: &[SimilarArtistEntry],
    view: &ViewState,
    selected: usize,
    area: Rect,
) {
    let s = t();
    if artists.is_empty() {
        let msg =
            Paragraph::new(Span::styled(s.no_tracks, Theme::dim())).alignment(Alignment::Center);
        frame.render_widget(msg, area);
        return;
    }

    let header = Row::new(vec![
        Cell::from(Span::styled("#", Theme::dim())),
        Cell::from(Span::styled(s.header_title, Theme::dim())),
        Cell::from(Span::styled(s.fans_label.trim(), Theme::dim())),
    ])
    .height(1);

    let rows: Vec<Row> = artists
        .iter()
        .enumerate()
        .map(|(i, artist)| {
            let mut name = vec![Span::styled(artist.name.as_str(), Theme::text())];
            if view.is_artist_favorite(&artist.artist_id) {
                name.push(Span::styled(" ♥", heart_style()));
            }
            Row::new(vec![
                Cell::from(Span::styled(format!("{:>3}", i + 1), Theme::dim())),
                Cell::from(Line::from(name)),
                Cell::from(Span::styled(format_fans(artist.nb_fan), Theme::dim())),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(4),
        Constraint::Min(20),
        Constraint::Length(10),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::NONE)
                .padding(ratatui::widgets::Padding::new(1, 1, 0, 0)),
        )
        .row_highlight_style(Theme::highlight())
        .highlight_symbol("> ");

    let mut table_state = view.table_state(RowsKind::ArtistDetail, selected);
    frame.render_stateful_widget(table, area, &mut table_state);
    view.record_rows(
        area,
        1, // header (this table has no title line)
        table_state.offset(),
        artists.len(),
        RowsKind::ArtistDetail,
    );
}

fn format_fans(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}
