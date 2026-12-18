use ratatui::prelude::*;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use std::sync::LazyLock;
use std::time::Instant;

use crate::client::{ClickTarget, ViewState};
use crate::theme::Theme;
use deezer_core::player::state::PlaybackStatus;

/// Blank columns drawn between two category labels.
const CATEGORY_GAP: u16 = 2;

/// Draw the centered row of category chips shared by the tab pages, and record
/// each label as clickable.
pub fn draw_category_menu(
    frame: &mut Frame,
    view: &ViewState,
    area: Rect,
    labels: &[&str],
    current: usize,
) {
    draw_chip_menu(frame, view, area, labels, current, ClickTarget::Category);
}

/// Draw a centered row of chips, recording each one as clickable. `target` maps
/// a chip's index to the click it stands for.
pub fn draw_chip_menu(
    frame: &mut Frame,
    view: &ViewState,
    area: Rect,
    labels: &[&str],
    current: usize,
    target: fn(usize) -> ClickTarget,
) {
    let active = Style::default()
        .fg(Theme::primary())
        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);

    let mut spans = Vec::with_capacity(labels.len() * 2);
    for (i, label) in labels.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(
                " ".repeat(CATEGORY_GAP as usize),
                Theme::dim(),
            ));
        }
        spans.push(Span::styled(
            *label,
            if i == current { active } else { Theme::dim() },
        ));
    }

    let line = Line::from(spans);
    let total = line.width() as u16;
    frame.render_widget(Paragraph::new(line).alignment(Alignment::Center), area);

    // Mirror the centering ratatui applies, so the recorded rects line up with
    // what was drawn. A menu too wide for the area is truncated, not centered.
    if total > area.width {
        return;
    }
    let mut x = area.x + (area.width - total) / 2;
    for (i, label) in labels.iter().enumerate() {
        let width = Span::raw(*label).width() as u16;
        let rect = Rect {
            x,
            y: area.y,
            width,
            height: 1,
        };
        view.record_click(rect, target(i));
        x += width + CATEGORY_GAP;
    }
}

/// Clickable rects of a `Tabs` widget's titles, in render order: ratatui pads
/// every title with one space on each side and separates them by a one-cell
/// divider.
pub fn tab_rects(area: Rect, titles: &[&str]) -> Vec<Rect> {
    let mut rects = Vec::with_capacity(titles.len());
    let mut x = area.x;
    for title in titles {
        if x >= area.right() {
            break;
        }
        // A tab clipped by the area's edge stays clickable over what shows of it.
        let width = (Span::raw(*title).width() as u16 + 2).min(area.right() - x);
        rects.push(Rect {
            x,
            y: area.y,
            width,
            height: 1,
        });
        x += width + 1; // divider
    }
    rects
}

/// Marker for the loaded-but-not-running track. Deliberately unlike the `>`
/// selection cursor — the two used to be `▶` and `>`, which read as the same
/// arrow at a glance.
const PAUSED_MARKER: &str = "⏸";

/// Frames of the playing-row marker: two audio bars pulsing on a beat. A
/// braille cell is 2 columns of 4 dots, so one character holds both bars —
/// each frame is a left height plus a right height, filled from the bottom
/// (dots 7,3,2,1 on the left, 8,6,5,4 on the right).
///
/// Heights, two beats per loop: `11 32 44 34 23 12 | 11 23 44 43 32 21`.
const PULSE: [&str; 12] = ["⣀", "⣦", "⣿", "⣾", "⣴", "⣠", "⣀", "⣴", "⣿", "⣷", "⣦", "⣄"];

/// 12 frames of two beats: 100 ms reads as a beat rather than a flicker.
const PULSE_INTERVAL_MS: u128 = 100;

/// Width of the status column: selection cursor + playback marker + heart.
pub const STATUS_WIDTH: u16 = 3;

/// Wall-clock origin of the animation, so every row pulses in phase regardless
/// of when it was first drawn.
static PULSE_ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Marker for the current track: pulsing while it plays, a static pause glyph
/// otherwise — a stopped animation would read as a frozen UI.
fn current_track_marker(status: PlaybackStatus) -> &'static str {
    if status == PlaybackStatus::Playing {
        let step = PULSE_ORIGIN.elapsed().as_millis() / PULSE_INTERVAL_MS;
        PULSE[(step % PULSE.len() as u128) as usize]
    } else {
        PAUSED_MARKER
    }
}

/// Status column of a track row:
/// - 1st character: `>` if selected, else ` `
/// - 2nd character: pulse (playing) / `⏸` (paused) for the current track, else ` `
/// - 3rd character: `♥` if favorite, else ` `
pub fn track_status(
    is_selected: bool,
    is_playing: bool,
    is_favorite: bool,
    status: PlaybackStatus,
) -> Line<'static> {
    let cursor = if is_selected { ">" } else { " " };
    let bullet = if is_playing {
        current_track_marker(status)
    } else {
        " "
    };
    let heart = if is_favorite { "♥" } else { " " };
    Line::from(vec![
        // Bold only: no explicit colors, so the cell inherits the row style and
        // does not paint a colored background down the left edge of the table.
        Span::styled(cursor, Style::default().add_modifier(Modifier::BOLD)),
        Span::styled(
            bullet,
            if is_playing {
                Style::default()
                    .fg(Theme::primary())
                    .add_modifier(Modifier::BOLD)
            } else {
                Theme::dim()
            },
        ),
        Span::styled(
            heart,
            if is_favorite {
                heart_style()
            } else {
                Theme::dim()
            },
        ),
    ])
}

/// The ♥ of a favorite track, album or artist.
pub fn heart_style() -> Style {
    Style::default()
        .fg(Color::Rgb(255, 75, 100))
        .add_modifier(Modifier::BOLD)
}

/// Render a `[key] label` (or bare `key label`) hint string with the key on a
/// "chip" (brackets stripped) and the label dimmed. Keeps inline shortcut hints
/// consistent with the rest of the app.
pub fn shortcut_hint(text: &'static str) -> Line<'static> {
    // "[key] label": chip the bracket contents, dim the rest.
    if let Some(close) = text.find(']') {
        let open = text.find('[').map_or(0, |i| i + 1);
        return Line::from(vec![
            Span::styled(&text[open..close], Theme::shortcut_key()),
            Span::styled(&text[close + 1..], Theme::dim()),
        ]);
    }
    // Bare "key label": chip up to the first space.
    if let Some(sp) = text.find(' ') {
        return Line::from(vec![
            Span::styled(&text[..sp], Theme::shortcut_key()),
            Span::styled(&text[sp..], Theme::dim()),
        ]);
    }
    Line::from(Span::styled(text, Theme::shortcut_key()))
}

/// Render a string with one or more `[key]` segments as a Line: each bracketed
/// key becomes a chip (brackets stripped), surrounding text is dimmed. For
/// border titles and hints that embed several keys.
pub fn shortcut_line(text: &'static str) -> Line<'static> {
    let mut spans = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(close_rel) = rest[open..].find(']') else {
            break;
        };
        let close = open + close_rel;
        if open > 0 {
            spans.push(Span::styled(&rest[..open], Theme::dim()));
        }
        spans.push(Span::styled(&rest[open + 1..close], Theme::shortcut_key()));
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() {
        spans.push(Span::styled(rest, Theme::dim()));
    }
    Line::from(spans)
}

/// Deezer logo in pixel art using Unicode block characters.
/// Rendered in Deezer purple.
// pub fn deezer_logo() -> Paragraph<'static> {
//     let logo = vec![
//         Line::from(Span::styled(
//             "     \u{2593}\u{2593}       \u{2593}\u{2593}",
//             Style::default().fg(Theme::primary()),
//         )),
//         Line::from(Span::styled(
//             "   \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593} \u{2593} \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}",
//             Style::default().fg(Theme::primary()),
//         )),
//         Line::from(Span::styled(
//             "\u{2593}\u{2593} \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593} \u{2593}\u{2593}",
//             Style::default().fg(Theme::primary()),
//         )),
//         Line::from(Span::styled(
//             "\u{2593}\u{2593} \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593} \u{2593}\u{2593}",
//             Style::default().fg(Theme::primary()),
//         )),
//         Line::from(Span::styled(
//             "\u{2593}\u{2593} \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593} \u{2593}\u{2593}",
//             Style::default().fg(Theme::secondary()),
//         )),
//         Line::from(Span::styled(
//             "   \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}",
//             Style::default().fg(Theme::secondary()),
//         )),
//         Line::from(Span::styled(
//             "     \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}",
//             Style::default().fg(Theme::secondary()),
//         )),
//         Line::from(Span::styled(
//             "       \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2593}",
//             Style::default().fg(Theme::secondary()),
//         )),
//         Line::from(Span::styled(
//             "         \u{2593}\u{2593}\u{2593}",
//             Style::default().fg(Theme::secondary()),
//         )),
//     ];

//     Paragraph::new(logo)
// }

pub fn deezer_logo() -> Paragraph<'static> {
    let logo = vec![
        Line::from(Span::styled(
            r"  ____                                   ",
            Style::default().fg(Theme::primary()),
        )),
        Line::from(Span::styled(
            r" |  _ \  ___  ___ _______ _ __           ",
            Style::default().fg(Theme::primary()),
        )),
        Line::from(Span::styled(
            r" | | | |/ _ \/ _ \_  / _ \ '__|          ",
            Style::default().fg(Theme::primary()),
        )),
        Line::from(Span::styled(
            r" | |_| |  __/  __// /  __/ |             ",
            Style::default().fg(Theme::secondary()),
        )),
        Line::from(Span::styled(
            r" |____/ \___|\___/___\___|_|  TUI        ",
            Style::default().fg(Theme::secondary()),
        )),
    ];

    Paragraph::new(logo).alignment(Alignment::Center)
}

/// Renders the Deezer logo centered within area.
pub fn render_logo(frame: &mut Frame, area: Rect) {
    // for pixel logo
    // const LOGO_W: u16 = 21;
    // const LOGO_H: u16 = 9;
    const LOGO_W: u16 = 44;
    const LOGO_H: u16 = 7;
    let logo_area = Rect {
        x: area.x + (area.width.saturating_sub(LOGO_W)) / 2 + 2,
        y: area.y + (area.height.saturating_sub(LOGO_H)) / 2 - 1,
        width: LOGO_W.min(area.width),
        height: LOGO_H.min(area.height),
    };
    frame.render_widget(deezer_logo(), logo_area);
}

/// Split a table's `area` (`header` lines, then data rows) for a scrollbar
/// when its `len` rows overflow: returns the table's area and the one-column
/// track beside its data rows, or the untouched area and `None` when
/// everything fits.
pub fn split_list_scrollbar(area: Rect, header: u16, len: usize) -> (Rect, Option<Rect>) {
    let rows = area.height.saturating_sub(header);
    if len <= rows as usize || area.width < 2 {
        return (area, None);
    }
    let table = Rect {
        width: area.width - 1,
        ..area
    };
    let track = Rect {
        x: area.right() - 1,
        y: area.y + header,
        width: 1,
        height: rows,
    };
    (table, Some(track))
}

/// Scrollbar in `track` for a list of `len` rows drawn from `offset`: the thumb
/// spans the visible share of the list, at the visible position.
///
/// Drawn by hand rather than with ratatui's `Scrollbar`, which rounds both ends
/// of the thumb independently and so makes it grow and shrink by a cell as the
/// list scrolls.
pub fn draw_list_scrollbar(frame: &mut Frame, track: Rect, offset: usize, len: usize) {
    let (start, size) = scrollbar_thumb(track.height as usize, offset, len);
    let thumb = Style::default().fg(Theme::primary());
    let buf = frame.buffer_mut();
    for i in 0..track.height {
        let on_thumb = (start..start + size).contains(&(i as usize));
        let (symbol, style) = if on_thumb {
            ("█", thumb)
        } else {
            ("│", Theme::dim())
        };
        buf[(track.x, track.y + i)]
            .set_symbol(symbol)
            .set_style(style);
    }
}

/// First cell and length of a scrollbar thumb on a `visible`-cell track, for a
/// list of `len` rows scrolled to `offset`. The length depends only on the
/// visible share of the list, so it stays constant while scrolling.
fn scrollbar_thumb(visible: usize, offset: usize, len: usize) -> (usize, usize) {
    if visible == 0 || len <= visible {
        return (0, visible);
    }
    let size = ((visible * visible + len / 2) / len).clamp(1, visible);
    let max_offset = len - visible;
    let travel = visible - size;
    let start = (offset.min(max_offset) * travel + max_offset / 2) / max_offset;
    (start, size)
}

/// Draw a compact 2-row header (1 text row + bottom hairline) used by Modern
/// layout views: section title on the left, inline clickable `/ Filter` field,
/// and an optional right-aligned shortcut action (e.g. `g Shuffle`).
#[allow(clippy::too_many_arguments)]
pub fn draw_compact_filter_header(
    frame: &mut Frame,
    view: &ViewState,
    area: Rect,
    title: &str,
    filter_input: &str,
    filter_placeholder: &str,
    is_typing: bool,
    action: Option<(&'static str, &'static str, ClickTarget)>,
) {
    let border_style = if is_typing || (!view.sidebar_focused && !view.queue_focused) {
        Theme::border_focused()
    } else {
        Theme::border()
    };
    let block = ratatui::widgets::Block::default()
        .borders(ratatui::widgets::Borders::BOTTOM)
        .border_style(border_style);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let action_w = action.map_or(0, |(k, lbl, _)| {
        (k.chars().count() + 1 + lbl.chars().count() + 3) as u16
    });
    let title_str = format!(" {} ", title.trim());
    let title_w = (title_str.chars().count() as u16).min(inner.width / 2);

    let constraints = if action_w > 0 {
        vec![
            Constraint::Length(title_w),
            Constraint::Length(1),
            Constraint::Min(8),
            Constraint::Length(1),
            Constraint::Length(action_w.min(inner.width / 2)),
        ]
    } else {
        vec![
            Constraint::Length(title_w),
            Constraint::Length(1),
            Constraint::Min(8),
        ]
    };

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(constraints)
        .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled(title_str, Theme::title())),
        cols[0],
    );

    // Inline filter field
    let filter_area = cols[2];
    let pill_bg = if Theme::is_transparent() {
        Color::Reset
    } else {
        Theme::surface()
    };
    const PREFIX: &str = " / ";
    let text_span = if filter_input.is_empty() && !is_typing {
        Span::styled(filter_placeholder, Theme::dim().bg(pill_bg))
    } else {
        Span::styled(
            filter_input,
            if is_typing {
                Theme::text().bg(pill_bg).add_modifier(Modifier::BOLD)
            } else {
                Theme::text().bg(pill_bg)
            },
        )
    };
    let used = PREFIX.len()
        + if filter_input.is_empty() && !is_typing {
            filter_placeholder.chars().count()
        } else {
            filter_input.chars().count()
        };
    let pad = (filter_area.width as usize).saturating_sub(used);
    let filter_line = Line::from(vec![
        Span::styled(" ", Style::default().bg(pill_bg)),
        Span::styled("/", Theme::shortcut_key().bg(pill_bg)),
        Span::styled(" ", Style::default().bg(pill_bg)),
        text_span,
        Span::styled(" ".repeat(pad), Style::default().bg(pill_bg)),
    ]);
    frame.render_widget(Paragraph::new(filter_line), filter_area);
    view.record_click(filter_area, ClickTarget::FilterInput);

    if is_typing {
        let max_cursor = filter_area.width.saturating_sub(1);
        let cursor_offset =
            (PREFIX.len() as u16 + filter_input.chars().count() as u16).min(max_cursor);
        frame.set_cursor_position(Position::new(filter_area.x + cursor_offset, filter_area.y));
    }

    if let Some((key, label, target)) = action {
        let act_area = cols[4];
        let act_line = Line::from(vec![
            Span::raw(" "),
            Span::styled(key, Theme::shortcut_key()),
            Span::raw(" "),
            Span::styled(
                label,
                Style::default()
                    .fg(Theme::text_color())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
        ]);
        frame.render_widget(
            Paragraph::new(act_line).alignment(Alignment::Right),
            act_area,
        );
        view.record_click(act_area, target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(line: &Line<'static>) -> String {
        line.spans.iter().map(|sp| sp.content.as_ref()).collect()
    }

    /// Paused swaps the pulse for a static marker.
    #[test]
    fn track_status_displays_expected_characters() {
        let paused = PlaybackStatus::Paused;
        assert_eq!(
            cells(&track_status(true, true, true, paused)),
            format!(">{PAUSED_MARKER}♥")
        );
        assert_eq!(cells(&track_status(false, false, false, paused)), "   ");
        assert_eq!(cells(&track_status(true, false, true, paused)), "> ♥");
        assert_eq!(
            cells(&track_status(false, true, false, paused)),
            format!(" {PAUSED_MARKER} ")
        );
    }

    /// A frame wider than one cell would make the column jitter mid-animation.
    #[test]
    fn every_marker_is_one_cell_wide() {
        for frame in PULSE {
            assert_eq!(frame.chars().count(), 1, "{frame:?}");
        }
        assert_eq!(PAUSED_MARKER.chars().count(), 1);
    }

    /// The cursor, marker and heart must fill exactly the declared column.
    #[test]
    fn status_column_matches_its_declared_width() {
        for status in [PlaybackStatus::Playing, PlaybackStatus::Paused] {
            for is_current in [true, false] {
                let line = track_status(true, is_current, true, status);
                assert_eq!(cells(&line).chars().count(), STATUS_WIDTH as usize);
            }
        }
    }

    /// Playing swaps the static marker for a pulse frame.
    #[test]
    fn track_status_pulses_while_playing() {
        let line = track_status(false, true, false, PlaybackStatus::Playing);
        let s = cells(&line);
        assert_eq!(s.chars().count(), STATUS_WIDTH as usize);
        let marker = s.chars().nth(1).unwrap().to_string();
        assert!(PULSE.contains(&marker.as_str()), "{s:?}");
    }

    /// Rows that are not the current track never show a marker, whatever the
    /// player is doing.
    #[test]
    fn track_status_leaves_other_rows_blank_while_playing() {
        assert_eq!(
            cells(&track_status(false, false, false, PlaybackStatus::Playing)),
            "   "
        );
    }

    /// Decode a braille cell into its two bar heights, bottom-up.
    fn bar_heights(frame: &str) -> (usize, usize) {
        let bits = frame.chars().next().unwrap() as u32 - 0x2800;
        let height = |dots: [u32; 4]| dots.iter().take_while(|d| bits & *d != 0).count();
        // Left column: dots 7,3,2,1. Right column: dots 8,6,5,4.
        (
            height([0x40, 0x04, 0x02, 0x01]),
            height([0x80, 0x20, 0x10, 0x08]),
        )
    }

    /// Each bar must be filled from the bottom without gaps, or a mistyped
    /// codepoint shows up as a dot floating mid-cell.
    #[test]
    fn pulse_frames_are_two_bottom_anchored_bars() {
        let expected = [
            (1, 1),
            (3, 2),
            (4, 4),
            (3, 4),
            (2, 3),
            (1, 2),
            (1, 1),
            (2, 3),
            (4, 4),
            (4, 3),
            (3, 2),
            (2, 1),
        ];
        for (frame, want) in PULSE.iter().zip(expected) {
            let bits = frame.chars().next().unwrap() as u32 - 0x2800;
            let (left, right) = bar_heights(frame);
            assert_eq!((left, right), want, "{frame:?}");
            // No stray dots above the filled part of either column.
            let filled = [0x40, 0x04, 0x02, 0x01][..left].iter().sum::<u32>()
                + [0x80, 0x20, 0x10, 0x08][..right].iter().sum::<u32>();
            assert_eq!(bits, filled, "{frame:?} has a floating dot");
        }
    }

    /// Neighbouring duplicates would stall the animation mid-loop.
    #[test]
    fn pulse_never_repeats_a_frame_back_to_back() {
        for pair in PULSE.windows(2) {
            assert_ne!(pair[0], pair[1]);
        }
        assert_ne!(PULSE[PULSE.len() - 1], PULSE[0], "loop seam");
    }

    #[test]
    fn no_scrollbar_when_every_row_fits() {
        // 1 header line + 10 data rows.
        let area = Rect::new(0, 0, 40, 11);
        assert_eq!(split_list_scrollbar(area, 1, 10), (area, None));
        assert_eq!(split_list_scrollbar(area, 1, 0), (area, None));
    }

    #[test]
    fn scrollbar_thumb_keeps_its_size_and_reaches_both_ends() {
        // 300 rows, 20 visible: same thumb size at every scroll position.
        let (visible, len) = (20, 300);
        let sizes: std::collections::HashSet<usize> = (0..=len - visible)
            .map(|offset| scrollbar_thumb(visible, offset, len).1)
            .collect();
        assert_eq!(sizes.len(), 1, "thumb size changed while scrolling");
        assert_eq!(scrollbar_thumb(visible, 0, len).0, 0);
        let (start, size) = scrollbar_thumb(visible, len - visible, len);
        assert_eq!(start + size, visible);

        // Half the list visible: half the track.
        assert_eq!(scrollbar_thumb(10, 0, 20), (0, 5));
        assert_eq!(scrollbar_thumb(10, 10, 20), (5, 5));
        // Never moves backwards.
        let starts: Vec<usize> = (0..=280).map(|o| scrollbar_thumb(20, o, 300).0).collect();
        assert!(starts.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn scrollbar_beside_data_rows_when_overflowing() {
        let area = Rect::new(2, 3, 40, 11);
        let (table, track) = split_list_scrollbar(area, 1, 11);
        assert_eq!(table, Rect::new(2, 3, 39, 11));
        assert_eq!(track, Some(Rect::new(41, 4, 1, 10)));
    }
}
