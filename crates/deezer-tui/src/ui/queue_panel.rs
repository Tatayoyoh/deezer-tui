use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::client::{ClickTarget, ViewState};
use crate::i18n::t;
use crate::theme::Theme;
use crate::ui::common::{self, track_status};

/// Width in columns of the docked queue side panel on wide terminals.
pub const QUEUE_PANEL_WIDTH: u16 = 34;

/// Minimum terminal width required to dock the waiting list alongside content.
/// Below this threshold, `w` opens the existing modal `Overlay::WaitingList`.
pub const QUEUE_MIN_TERMINAL_WIDTH: u16 = 125;

/// Whether the docked queue side panel should be rendered this frame.
pub fn is_visible(view: &ViewState, area: Rect) -> bool {
    view.layout_mode.is_modern() && view.queue_docked && area.width >= QUEUE_MIN_TERMINAL_WIDTH
}

/// Draw the docked waiting list panel on the right side of the Modern layout.
pub fn draw(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();
    let focused = view.queue_focused;
    let bg = if Theme::is_transparent() {
        Color::Reset
    } else {
        Theme::surface()
    };

    let block = Block::default()
        .borders(Borders::LEFT)
        .border_style(if focused {
            Theme::border_focused()
        } else {
            Theme::border()
        })
        .style(Style::default().bg(bg));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 8 || inner.height < 4 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2), // Title + divider
            Constraint::Min(2),    // Queue tracks
        ])
        .split(inner);

    // Header row: title + count left, `w` close hint right
    let title = format!(" {} ({})", s.waiting_list.trim(), view.queue.len());
    let close_hint = "w ";
    let used = title.chars().count() + close_hint.len();
    let pad = (chunks[0].width as usize).saturating_sub(used);
    let header_row = Rect {
        height: 1,
        ..chunks[0]
    };
    let header_line = Line::from(vec![
        Span::styled(title, Theme::title().bg(bg)),
        Span::styled(" ".repeat(pad), Style::default().bg(bg)),
        Span::styled("w", Theme::shortcut_key().bg(bg)),
        Span::styled(" ", Style::default().bg(bg)),
    ]);
    frame.render_widget(Paragraph::new(header_line), header_row);
    view.record_click(header_row, ClickTarget::ToggleQueuePanel);

    if chunks[0].height >= 2 {
        let sep = Rect {
            y: chunks[0].y + 1,
            height: 1,
            ..chunks[0]
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                "─".repeat(sep.width as usize),
                Theme::border().bg(bg),
            )),
            sep,
        );
    }

    let list_area = chunks[1];
    if view.queue.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(s.queue_empty_subtitle, Theme::dim().bg(bg)))
                .alignment(Alignment::Center),
            list_area,
        );
        return;
    }

    // Reserve 2 lines for a small "NOW PLAYING" pinned header if current_track exists,
    // followed by the full scrollable queue (each item takes 2 lines: title+dur, artist).
    let (content_area, sb_track) = common::split_list_scrollbar(list_area, 0, view.queue.len() * 2);

    let visible_items = (content_area.height as usize / 2).max(1);
    let anchor = if focused {
        view.queue_selected.min(view.queue.len() - 1)
    } else {
        view.queue_index.min(view.queue.len() - 1)
    };
    let max_offset = view.queue.len().saturating_sub(visible_items);
    let offset = if anchor >= visible_items {
        (anchor + 1).saturating_sub(visible_items).min(max_offset)
    } else {
        0
    };

    let row_w = content_area.width as usize;
    for (vis_idx, (i, track)) in view
        .queue
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible_items)
        .enumerate()
    {
        let y = content_area.y + (vis_idx as u16) * 2;
        if y >= content_area.bottom() {
            break;
        }
        let is_selected = focused && i == view.queue_selected;
        let is_playing = i == view.queue_index
            && view
                .current_track
                .as_ref()
                .is_some_and(|ct| ct.track_id == track.track_id);
        let is_fav = view.is_track_favorite(&track.track_id);

        let dur = track.duration_secs();
        let dur_str = format!(" {:>2}:{:02}", dur / 60, dur % 60);
        let title_budget = row_w.saturating_sub(4 + dur_str.len());
        let title: String = if track.title.chars().count() > title_budget && title_budget > 1 {
            format!(
                "{}…",
                track
                    .title
                    .chars()
                    .take(title_budget - 1)
                    .collect::<String>()
            )
        } else {
            track.title.clone()
        };
        let pad = row_w.saturating_sub(4 + title.chars().count() + dur_str.len());

        let row1_rect = Rect {
            x: content_area.x,
            y,
            width: content_area.width,
            height: 1,
        };
        let row_bg = if is_selected { Theme::primary() } else { bg };

        let mut spans = track_status(is_selected, is_playing, is_fav, view.status).spans;
        spans.push(Span::styled(" ", Style::default().bg(row_bg)));
        if is_selected {
            spans = spans
                .into_iter()
                .map(|sp| Span::styled(sp.content, Theme::highlight()))
                .collect();
            spans.push(Span::styled(title, Theme::highlight()));
            spans.push(Span::styled(" ".repeat(pad), Theme::highlight()));
            spans.push(Span::styled(dur_str, Theme::highlight()));
        } else {
            for sp in &mut spans {
                sp.style = sp.style.bg(bg);
            }
            let title_style = if is_playing {
                Style::default()
                    .fg(Theme::primary())
                    .bg(bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Theme::text().bg(bg)
            };
            spans.push(Span::styled(title, title_style));
            spans.push(Span::styled(" ".repeat(pad), Style::default().bg(bg)));
            spans.push(Span::styled(dur_str, Theme::dim().bg(bg)));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), row1_rect);

        let click_h = if y + 1 < content_area.bottom() {
            let row2_rect = Rect {
                x: content_area.x,
                y: y + 1,
                width: content_area.width,
                height: 1,
            };
            let artist_budget = row_w.saturating_sub(4);
            let artist: String =
                if track.artist.chars().count() > artist_budget && artist_budget > 1 {
                    format!(
                        "{}…",
                        track
                            .artist
                            .chars()
                            .take(artist_budget - 1)
                            .collect::<String>()
                    )
                } else {
                    track.artist.clone()
                };
            let artist_pad = row_w.saturating_sub(4 + artist.chars().count());
            let line2 = if is_selected {
                Line::from(Span::styled(
                    format!("    {artist}{}", " ".repeat(artist_pad)),
                    Theme::highlight(),
                ))
            } else {
                Line::from(Span::styled(
                    format!("    {artist}{}", " ".repeat(artist_pad)),
                    Theme::dim().bg(bg),
                ))
            };
            frame.render_widget(Paragraph::new(line2), row2_rect);
            2
        } else {
            1
        };

        view.record_click(
            Rect {
                x: content_area.x,
                y,
                width: content_area.width,
                height: click_h,
            },
            ClickTarget::QueueRow(i),
        );
    }

    if let Some(track) = sb_track {
        common::draw_list_scrollbar(frame, track, offset * 2, view.queue.len() * 2);
    }
}
