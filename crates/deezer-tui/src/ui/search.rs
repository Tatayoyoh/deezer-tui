use deezer_core::api::models::{DisplayItem, ItemKind};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table};

use crate::client::{ClickTarget, InputMode, RowsKind, ViewState};
use crate::i18n::t;
use crate::protocol::SearchCategory;
use crate::theme::Theme;
use crate::ui::common;
use crate::ui::common::{track_status, STATUS_WIDTH};

/// Column width constraints for a search category's table. Lives next to the
/// table it lays out, like the headers it lines up with, rather than in the IPC
/// types.
fn column_widths(category: SearchCategory) -> [Constraint; 5] {
    match category {
        SearchCategory::All => [
            Constraint::Length(STATUS_WIDTH),
            Constraint::Percentage(45),
            Constraint::Length(12),
            Constraint::Percentage(35),
            Constraint::Length(0),
        ],
        SearchCategory::Album => [
            Constraint::Length(STATUS_WIDTH),
            Constraint::Percentage(40),
            Constraint::Percentage(30),
            Constraint::Length(0),
            Constraint::Length(10),
        ],
        SearchCategory::Artist => [
            Constraint::Length(STATUS_WIDTH),
            Constraint::Percentage(45),
            Constraint::Percentage(25),
            Constraint::Length(0),
            Constraint::Length(0),
        ],
        _ => [
            Constraint::Length(STATUS_WIDTH),
            Constraint::Percentage(35),
            Constraint::Percentage(25),
            Constraint::Percentage(25),
            Constraint::Length(6),
        ],
    }
}

/// Details column of the All category, prefixed with what the detail is
/// ("Artist: Metallica", "Author: …", "Podcast: …").
fn all_detail(item: &DisplayItem) -> String {
    let s = t();
    let label = match item.kind() {
        ItemKind::Track | ItemKind::Album => s.header_artist,
        ItemKind::Playlist => s.header_author,
        ItemKind::Episode => s.header_podcast,
        ItemKind::Artist | ItemKind::Podcast | ItemKind::Profile => "",
    };
    if label.is_empty() || item.col3.is_empty() {
        item.col3.clone()
    } else {
        format!("{label}: {}", item.col3)
    }
}

pub fn draw(frame: &mut Frame, view: &mut ViewState, area: Rect) {
    let has_results = !view.search_display.is_empty() || view.search_loading;

    if view.layout_mode.is_modern() {
        if !view.search_display.is_empty() {
            let pill_rows = wrap_search_category_pills(area.width);
            let cat_h = pill_rows.len() as u16;
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(2),     // Compact search input
                    Constraint::Length(cat_h), // All search sub-sections (wraps on small screens)
                    Constraint::Min(3),        // Results table
                ])
                .split(area);

            draw_modern_search_bar(frame, view, chunks[0]);
            draw_modern_category_pills(frame, view, chunks[1], &pill_rows);
            draw_results_table(frame, view, chunks[2]);
        } else {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(2), // Compact search input
                    Constraint::Min(3),    // Logo or empty message
                ])
                .split(area);

            draw_modern_search_bar(frame, view, chunks[0]);
            draw_results_table(frame, view, chunks[1]);
        }
        return;
    }

    if has_results {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3), // Search input
                Constraint::Length(1), // Category menu
                Constraint::Min(3),    // Results table
            ])
            .split(area);

        draw_search_input(frame, view, chunks[0]);
        draw_category_menu(frame, view, chunks[1]);
        draw_results_table(frame, view, chunks[2]);
    } else {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3), // Search input
                Constraint::Min(3),    // Results table (logo or empty msg)
            ])
            .split(area);

        draw_search_input(frame, view, chunks[0]);
        draw_results_table(frame, view, chunks[1]);
    }
}

/// Group all `SearchCategory::ALL` pills into rows that fit `max_width`, so
/// every sub-section stays visible and clickable even on narrow terminals.
fn wrap_search_category_pills(max_width: u16) -> Vec<Vec<(usize, &'static str, u16)>> {
    let s = t();
    let mut rows: Vec<Vec<(usize, &'static str, u16)>> = Vec::new();
    let mut current: Vec<(usize, &'static str, u16)> = Vec::new();
    let mut row_w: u16 = 0;
    let avail = max_width.saturating_sub(2);

    for (idx, &cat) in SearchCategory::ALL.iter().enumerate() {
        let lbl = s.search_category_label(cat);
        let pill_w = lbl.chars().count() as u16 + 2;
        let gap = u16::from(!current.is_empty());
        if !current.is_empty() && row_w + gap + pill_w > avail {
            rows.push(std::mem::take(&mut current));
            row_w = 0;
        }
        let gap = u16::from(!current.is_empty());
        current.push((idx, lbl, pill_w));
        row_w += gap + pill_w;
    }
    if !current.is_empty() {
        rows.push(current);
    }
    rows
}

/// Compact 2-row search input bar for Modern layout.
fn draw_modern_search_bar(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();
    let is_typing = view.input_mode == InputMode::Typing;
    let content_focused = !view.sidebar_focused && !view.queue_focused;
    let block =
        Block::default()
            .borders(Borders::BOTTOM)
            .border_style(if is_typing || content_focused {
                Theme::border_focused()
            } else {
                Theme::border()
            });
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 4 || inner.height == 0 {
        return;
    }

    let pill_bg = if Theme::is_transparent() {
        Color::Reset
    } else {
        Theme::surface()
    };

    const PREFIX: &str = " / ";
    let text_span = if view.search_input.is_empty() && !is_typing {
        Span::styled(s.search_placeholder, Theme::dim().bg(pill_bg))
    } else {
        Span::styled(
            &view.search_input,
            if is_typing {
                Theme::text().bg(pill_bg).add_modifier(Modifier::BOLD)
            } else {
                Theme::text().bg(pill_bg)
            },
        )
    };
    let text_len = if view.search_input.is_empty() && !is_typing {
        s.search_placeholder.chars().count()
    } else {
        view.search_input.chars().count()
    };
    let pad = (inner.width as usize).saturating_sub(PREFIX.len() + text_len);
    let input_line = Line::from(vec![
        Span::styled(" ", Style::default().bg(pill_bg)),
        Span::styled("/", Theme::shortcut_key().bg(pill_bg)),
        Span::styled(" ", Style::default().bg(pill_bg)),
        text_span,
        Span::styled(" ".repeat(pad), Style::default().bg(pill_bg)),
    ]);
    frame.render_widget(Paragraph::new(input_line), inner);
    view.record_click(inner, ClickTarget::FilterInput);

    if is_typing {
        let max_cursor = inner.width.saturating_sub(1);
        let cursor_off =
            (PREFIX.len() as u16 + view.search_input.chars().count() as u16).min(max_cursor);
        frame.set_cursor_position(Position::new(inner.x + cursor_off, inner.y));
    }
}

/// Draw all wrapped search category pills, recording every one as clickable.
fn draw_modern_category_pills(
    frame: &mut Frame,
    view: &ViewState,
    area: Rect,
    rows: &[Vec<(usize, &'static str, u16)>],
) {
    let pill_bg = if Theme::is_transparent() {
        Color::Reset
    } else {
        Theme::surface()
    };

    for (row_idx, row) in rows.iter().enumerate() {
        let y = area.y + row_idx as u16;
        if y >= area.bottom() {
            break;
        }
        let mut spans = Vec::with_capacity(row.len() * 2 + 1);
        spans.push(Span::raw(" "));
        let mut x = area.x + 1;
        for (pos, &(idx, lbl, w)) in row.iter().enumerate() {
            if pos > 0 {
                spans.push(Span::raw(" "));
                x += 1;
            }
            let is_active = SearchCategory::ALL.get(idx) == Some(&view.search_category);
            let style = if is_active {
                Theme::highlight()
            } else {
                Theme::dim().bg(pill_bg)
            };
            spans.push(Span::styled(format!(" {lbl} "), style));
            view.record_click(
                Rect {
                    x,
                    y,
                    width: w.min(area.right().saturating_sub(x)),
                    height: 1,
                },
                ClickTarget::Category(idx),
            );
            x += w;
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect {
                x: area.x,
                y,
                width: area.width,
                height: 1,
            },
        );
    }
}

fn draw_search_input(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();
    let is_typing = view.input_mode == InputMode::Typing;
    let input_block = Block::default()
        .borders(Borders::ALL)
        .border_style(if is_typing {
            Theme::border_focused()
        } else {
            Theme::border()
        })
        .title(common::shortcut_line(if is_typing {
            s.search_title_typing
        } else {
            s.search_title_normal
        }))
        .title_style(Theme::title());

    let input_text = if view.search_input.is_empty() && !is_typing {
        Span::styled(s.search_placeholder, Theme::dim())
    } else {
        Span::styled(&view.search_input, Theme::text())
    };

    let input = Paragraph::new(input_text).block(input_block);
    frame.render_widget(input, area);
    view.record_click(area, ClickTarget::FilterInput);

    if is_typing {
        let cursor_x = area.x + 1 + view.search_input.len() as u16;
        let cursor_y = area.y + 1;
        frame.set_cursor_position(Position::new(cursor_x, cursor_y));
    }
}

fn draw_category_menu(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();
    let labels: Vec<&str> = SearchCategory::ALL
        .iter()
        .map(|cat| s.search_category_label(*cat))
        .collect();
    let current = SearchCategory::ALL
        .iter()
        .position(|cat| *cat == view.search_category)
        .unwrap_or(0);
    common::draw_category_menu(frame, view, area, &labels, current);
}

fn draw_results_table(frame: &mut Frame, view: &mut ViewState, area: Rect) {
    let s = t();
    if view.search_loading {
        let loading =
            Paragraph::new(Span::styled(s.searching, Theme::dim())).alignment(Alignment::Center);
        frame.render_widget(loading, area);
        return;
    }

    if view.search_display.is_empty() {
        if view.search_input.is_empty() {
            // No search performed yet — show text logo
            common::render_logo(frame, area);
        } else {
            let empty_msg = Paragraph::new(Span::styled(s.no_results, Theme::dim()))
                .alignment(Alignment::Center);
            frame.render_widget(empty_msg, area);
        }
        return;
    }

    let headers = s.search_category_headers(view.search_category);
    let header = Row::new(vec![
        Cell::from(Span::raw("")),
        Cell::from(Span::styled(headers[0], Theme::dim())),
        Cell::from(Span::styled(headers[1], Theme::dim())),
        Cell::from(Span::styled(headers[2], Theme::dim())),
        Cell::from(Span::styled(headers[3], Theme::dim())),
    ])
    .height(1);

    let is_all = view.search_category == SearchCategory::All;
    let modern = view.layout_mode.is_modern();
    let rows: Vec<Row> = view
        .search_display
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let is_playing = item
                .track
                .as_ref()
                .is_some_and(|t| view.is_playing_track(&t.track_id));
            // A track row also carries its album and artist ids: go by kind.
            let is_fav = match item.kind() {
                ItemKind::Track => item
                    .track
                    .as_ref()
                    .is_some_and(|t| view.is_track_favorite(&t.track_id)),
                ItemKind::Album => item
                    .album_id
                    .as_ref()
                    .is_some_and(|id| view.is_album_favorite(id)),
                ItemKind::Artist => item
                    .artist_id
                    .as_ref()
                    .is_some_and(|id| view.is_artist_favorite(id)),
                _ => false,
            };
            let title_cell = if modern && is_all && i == 0 {
                Cell::from(Line::from(vec![
                    Span::styled(
                        "★ ",
                        Style::default()
                            .fg(Theme::secondary())
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(&item.col1, Theme::title()),
                ]))
            } else {
                Cell::from(Span::styled(&item.col1, Theme::text()))
            };
            Row::new(vec![
                Cell::from(track_status(
                    i == view.search_selected && !view.sidebar_focused && !view.queue_focused,
                    is_playing,
                    is_fav,
                    view.status,
                )),
                title_cell,
                Cell::from(Span::styled(
                    if is_all {
                        s.item_kind_label(item.kind())
                    } else {
                        item.col2.as_str()
                    },
                    Style::default().fg(Theme::primary()),
                )),
                Cell::from(Span::styled(
                    if is_all {
                        all_detail(item)
                    } else {
                        item.col3.clone()
                    },
                    Theme::dim(),
                )),
                Cell::from(Span::styled(&item.col4, Theme::dim())),
            ])
        })
        .collect();

    let title = if modern && is_all && !view.search_display.is_empty() {
        format!(
            " ★ {}  ·  {} ",
            s.search_best_result,
            s.results_title(view.search_display.len()).trim()
        )
    } else {
        s.results_title(view.search_display.len())
    };
    let widths = column_widths(view.search_category);
    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::NONE)
                .title(title)
                .title_style(Theme::title()),
        )
        .row_highlight_style(if view.sidebar_focused || view.queue_focused {
            Style::default()
        } else {
            Theme::highlight()
        })
        .highlight_symbol("");

    let mut table_state = view.table_state(RowsKind::Tab, view.search_selected);
    frame.render_stateful_widget(table, area, &mut table_state);
    view.record_rows(
        area,
        2, // title + header
        table_state.offset(),
        view.search_display.len(),
        RowsKind::Tab,
    );
}
