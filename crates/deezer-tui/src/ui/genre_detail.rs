use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table};

use crate::client::{ClickTarget, Overlay, RowsKind, ViewState};
use crate::i18n::t;
use crate::protocol::GenreDetailSubTab;
use crate::theme::Theme;
use crate::ui::common;
use crate::ui::common::{track_status, STATUS_WIDTH};

pub fn draw(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();

    if view.genre_detail_loading {
        let loading = Paragraph::new(Span::styled(s.genre_detail_loading, Theme::dim()))
            .alignment(Alignment::Center);
        frame.render_widget(loading, area);
        return;
    }

    let Some(detail) = view.genre_detail.as_ref() else {
        let msg = Paragraph::new(Span::styled(s.genre_detail_no_data, Theme::dim()))
            .alignment(Alignment::Center);
        frame.render_widget(msg, area);
        return;
    };

    let (sub_tab, selected) = match view.overlay {
        Some(Overlay::GenreDetail { sub_tab, selected }) => (sub_tab, selected),
        _ => (GenreDetailSubTab::default(), 0),
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2), // Title
            Constraint::Length(1), // Sub-tab menu
            Constraint::Min(3),    // Content
        ])
        .split(area);

    draw_title(frame, &detail.name, chunks[0]);
    draw_sub_tab_menu(frame, view, sub_tab, chunks[1]);
    draw_content(frame, detail, view, sub_tab, selected, chunks[2]);
}

fn draw_title(frame: &mut Frame, name: &str, area: Rect) {
    let title_line = Line::from(vec![Span::styled(
        format!(" {name} "),
        Style::default()
            .fg(Theme::primary())
            .add_modifier(Modifier::BOLD),
    )]);
    frame.render_widget(Paragraph::new(title_line), area);
}

fn draw_sub_tab_menu(frame: &mut Frame, view: &ViewState, current: GenreDetailSubTab, area: Rect) {
    let s = t();
    let labels: Vec<&str> = GenreDetailSubTab::ALL
        .iter()
        .map(|tab| s.genre_detail_sub_tab_label(*tab))
        .collect();
    let current = GenreDetailSubTab::ALL
        .iter()
        .position(|tab| *tab == current)
        .unwrap_or(0);
    common::draw_chip_menu(
        frame,
        view,
        area,
        &labels,
        current,
        ClickTarget::GenreSubTab,
    );
}

fn draw_content(
    frame: &mut Frame,
    detail: &deezer_core::api::models::GenreDetail,
    view: &ViewState,
    sub_tab: GenreDetailSubTab,
    selected: usize,
    area: Rect,
) {
    let s = t();

    let (rows, header_cells, widths, count): (Vec<Row>, Vec<Cell>, Vec<Constraint>, usize) =
        match sub_tab {
            GenreDetailSubTab::Tracks => {
                let rows: Vec<Row> = detail
                    .tracks
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let dur = t.duration_secs();
                        let is_fav = view.is_track_favorite(&t.track_id);
                        Row::new(vec![
                            Cell::from(track_status(
                                i == selected,
                                view.is_playing_track(&t.track_id),
                                is_fav,
                                view.status,
                            )),
                            Cell::from(Span::styled(t.title.clone(), Theme::text())),
                            Cell::from(Span::styled(t.artist.clone(), Theme::text())),
                            Cell::from(Span::styled(t.album.clone(), Theme::dim())),
                            Cell::from(Span::styled(
                                format!("{}:{:02}", dur / 60, dur % 60),
                                Theme::dim(),
                            )),
                        ])
                    })
                    .collect();
                let header = vec![
                    Cell::from(Span::raw("")),
                    Cell::from(Span::styled(s.header_title, Theme::dim())),
                    Cell::from(Span::styled(s.header_artist, Theme::dim())),
                    Cell::from(Span::styled(s.header_album, Theme::dim())),
                    Cell::from(Span::styled(s.header_duration, Theme::dim())),
                ];
                let widths = vec![
                    Constraint::Length(STATUS_WIDTH),
                    Constraint::Percentage(35),
                    Constraint::Percentage(25),
                    Constraint::Percentage(25),
                    Constraint::Length(6),
                ];
                (rows, header, widths, detail.tracks.len())
            }
            GenreDetailSubTab::NewReleases => {
                let rows: Vec<Row> = detail
                    .new_releases
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        Row::new(vec![
                            Cell::from(track_status(
                                i == selected,
                                false,
                                view.is_album_favorite(&a.album_id),
                                view.status,
                            )),
                            Cell::from(Span::styled(a.title.clone(), Theme::text())),
                            Cell::from(Span::styled(a.artist.clone(), Theme::text())),
                            Cell::from(Span::styled(a.release_date.clone(), Theme::dim())),
                        ])
                    })
                    .collect();
                let header = vec![
                    Cell::from(Span::raw("")),
                    Cell::from(Span::styled(s.header_album, Theme::dim())),
                    Cell::from(Span::styled(s.header_artist, Theme::dim())),
                    Cell::from(Span::styled(s.discovery_date, Theme::dim())),
                ];
                let widths = vec![
                    Constraint::Length(STATUS_WIDTH),
                    Constraint::Fill(3),
                    Constraint::Fill(2),
                    Constraint::Length(s.discovery_date.chars().count().max(10) as u16),
                ];
                (rows, header, widths, detail.new_releases.len())
            }
            GenreDetailSubTab::Albums => {
                let rows: Vec<Row> = detail
                    .albums
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        Row::new(vec![
                            Cell::from(track_status(
                                i == selected,
                                false,
                                view.is_album_favorite(&a.album_id),
                                view.status,
                            )),
                            Cell::from(Span::styled(a.title.clone(), Theme::text())),
                            Cell::from(Span::styled(a.artist.clone(), Theme::text())),
                        ])
                    })
                    .collect();
                let header = vec![
                    Cell::from(Span::raw("")),
                    Cell::from(Span::styled(s.header_album, Theme::dim())),
                    Cell::from(Span::styled(s.header_artist, Theme::dim())),
                ];
                let widths = vec![
                    Constraint::Length(STATUS_WIDTH),
                    Constraint::Percentage(55),
                    Constraint::Percentage(45),
                ];
                (rows, header, widths, detail.albums.len())
            }
            GenreDetailSubTab::Artists => {
                let rows: Vec<Row> = detail
                    .artists
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        Row::new(vec![
                            Cell::from(track_status(
                                i == selected,
                                false,
                                view.is_artist_favorite(&a.artist_id),
                                view.status,
                            )),
                            Cell::from(Span::styled(a.name.clone(), Theme::text())),
                        ])
                    })
                    .collect();
                let header = vec![
                    Cell::from(Span::raw("")),
                    Cell::from(Span::styled(s.header_artist, Theme::dim())),
                ];
                let widths = vec![Constraint::Length(STATUS_WIDTH), Constraint::Fill(1)];
                (rows, header, widths, detail.artists.len())
            }
            GenreDetailSubTab::Playlists => {
                let rows: Vec<Row> = detail
                    .playlists
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        Row::new(vec![
                            Cell::from(track_status(i == selected, false, false, view.status)),
                            Cell::from(Span::styled(p.title.clone(), Theme::text())),
                            Cell::from(Span::styled(p.author.clone(), Theme::dim())),
                            Cell::from(Span::styled(format!("{}", p.nb_songs), Theme::dim())),
                        ])
                    })
                    .collect();
                let header = vec![
                    Cell::from(Span::raw("")),
                    Cell::from(Span::styled(s.header_playlist, Theme::dim())),
                    Cell::from(Span::styled(s.header_author, Theme::dim())),
                    Cell::from(Span::styled(s.header_tracks, Theme::dim())),
                ];
                let widths = vec![
                    Constraint::Length(STATUS_WIDTH),
                    Constraint::Percentage(45),
                    Constraint::Percentage(35),
                    Constraint::Length(6),
                ];
                (rows, header, widths, detail.playlists.len())
            }
            GenreDetailSubTab::Radios => {
                let rows: Vec<Row> = detail
                    .radios
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        Row::new(vec![
                            Cell::from(track_status(i == selected, false, false, view.status)),
                            Cell::from(Span::styled(r.title.clone(), Theme::text())),
                        ])
                    })
                    .collect();
                let header = vec![
                    Cell::from(Span::raw("")),
                    Cell::from(Span::styled(s.header_radio, Theme::dim())),
                ];
                let widths = vec![Constraint::Length(STATUS_WIDTH), Constraint::Fill(1)];
                (rows, header, widths, detail.radios.len())
            }
        };

    if count == 0 {
        let empty = Paragraph::new(Span::styled(s.genre_detail_empty, Theme::dim()))
            .alignment(Alignment::Center);
        frame.render_widget(empty, area);
        return;
    }

    let title = format!(" {} ({}) ", s.genre_detail_sub_tab_label(sub_tab), count);
    let header_row = Row::new(header_cells).height(1);
    let table = Table::new(rows, widths)
        .header(header_row)
        .block(
            Block::default()
                .borders(Borders::NONE)
                .title(title)
                .title_style(Theme::title()),
        )
        .row_highlight_style(Theme::highlight())
        .highlight_symbol("");

    let mut state = view.table_state(RowsKind::GenreDetail, selected.min(count - 1));
    frame.render_stateful_widget(table, area, &mut state);
    view.record_rows(
        area,
        2, // title + header
        state.offset(),
        count,
        RowsKind::GenreDetail,
    );
}
