use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table};

use crate::client::{ClickTarget, RowsKind, ViewState};
use crate::i18n::t;
use crate::theme::Theme;
use crate::ui::common::shortcut_line;

pub fn draw(frame: &mut Frame, view: &ViewState, area: Rect) {
    if view.layout_mode.is_modern() {
        let s = t();
        let title = s.genres_count_title(view.genres_filtered.len());
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2), // Compact header + inline filter
                Constraint::Min(3),    // Genres table
            ])
            .split(area);

        crate::ui::common::draw_compact_filter_header(
            frame,
            view,
            chunks[0],
            &title,
            &view.genres_filter_input,
            s.genres_filter_placeholder,
            view.genres_filter_typing,
            None,
        );
        draw_genres_table(frame, view, chunks[1]);
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Filter input
            Constraint::Min(3),    // Genres table
        ])
        .split(area);

    draw_filter_input(frame, view, chunks[0]);
    draw_genres_table(frame, view, chunks[1]);
}

fn draw_filter_input(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();
    let is_typing = view.genres_filter_typing;
    let input_block = Block::default()
        .borders(Borders::ALL)
        .border_style(if is_typing {
            Theme::border_focused()
        } else {
            Theme::border()
        })
        .title(shortcut_line(if is_typing {
            s.genres_filter_typing
        } else {
            s.genres_filter_normal
        }))
        .title_style(Theme::title());

    let input_text = if view.genres_filter_input.is_empty() && !is_typing {
        Span::styled(s.genres_filter_placeholder, Theme::dim())
    } else {
        Span::styled(&view.genres_filter_input, Theme::text())
    };

    let input = Paragraph::new(input_text).block(input_block);
    frame.render_widget(input, area);
    view.record_click(area, ClickTarget::FilterInput);

    if is_typing {
        let cursor_x = area.x + 1 + view.genres_filter_input.len() as u16;
        let cursor_y = area.y + 1;
        frame.set_cursor_position(Position::new(cursor_x, cursor_y));
    }
}

fn draw_genres_table(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();
    if view.genres_loading {
        let loading = Paragraph::new(Span::styled(s.genres_loading, Theme::dim()))
            .alignment(Alignment::Center);
        frame.render_widget(loading, area);
        return;
    }

    let filtered = &view.genres_filtered;

    if filtered.is_empty() {
        let empty = Paragraph::new(Span::styled(s.genres_no_results, Theme::dim()))
            .alignment(Alignment::Center);
        frame.render_widget(empty, area);
        return;
    }

    let header = Row::new(vec![
        Cell::from(Span::styled("#", Theme::dim())),
        Cell::from(Span::styled(s.header_genre, Theme::dim())),
    ])
    .height(1);

    let rows: Vec<Row> = filtered
        .iter()
        .enumerate()
        .map(|(i, genre)| {
            Row::new(vec![
                Cell::from(Span::styled(format!("{:>3}", i + 1), Theme::dim())),
                Cell::from(Span::styled(&genre.name, Theme::text())),
            ])
        })
        .collect();

    let title = s.genres_count_title(filtered.len());
    let modern = view.layout_mode.is_modern();
    let block = if modern {
        Block::default().borders(Borders::NONE)
    } else {
        Block::default()
            .borders(Borders::NONE)
            .title(title)
            .title_style(Theme::title())
    };
    let widths = [Constraint::Length(4), Constraint::Fill(1)];
    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(if view.sidebar_focused || view.queue_focused {
            Style::default()
        } else {
            Theme::highlight()
        })
        .highlight_symbol("> ");

    let mut table_state = view.table_state(RowsKind::Tab, view.genres_selected);
    frame.render_stateful_widget(table, area, &mut table_state);
    view.record_rows(
        area,
        if modern { 1 } else { 2 }, // header only in modern, title + header in classic
        table_state.offset(),
        filtered.len(),
        RowsKind::Tab,
    );
}
