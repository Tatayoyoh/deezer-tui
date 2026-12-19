use std::sync::LazyLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use ratatui::prelude::*;
use ratatui::Frame;

use crate::theme::Theme;

/// Wall-clock origin for smooth stateless snowfall animation.
static SNOW_ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);

/// True when the user's local calendar month is December (12).
/// Automatically turns off on January 1st.
pub fn is_december() -> bool {
    #[cfg(unix)]
    {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as libc::time_t);
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let ptr = unsafe { libc::localtime_r(&secs, &mut tm) };
        if !ptr.is_null() {
            return tm.tm_mon == 11;
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    is_december_utc_secs(secs)
}

/// Pure-Rust UTC month check (Howard Hinnant's civil-from-days algorithm) used
/// as a non-Unix fallback and for deterministic unit testing.
fn is_december_utc_secs(unix_secs: u64) -> bool {
    let z = (unix_secs / 86_400) as i64 + 719_468;
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    month == 12
}

/// Deterministic fast mixer so each snowflake gets stable base position, speed,
/// sway amplitude and glyph without allocating per-frame state.
fn hash_u64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn unit_f64(seed: u64) -> f64 {
    (hash_u64(seed) >> 11) as f64 / ((1_u64 << 53) as f64)
}

/// Render gentle multi-layer falling snow exclusively on empty background cells
/// inside the central content `area`. Never overwrites text, borders, highlight
/// bars, filter pills, or `protect` (cover artwork).
pub fn draw(frame: &mut Frame, area: Rect, protect: Option<Rect>) {
    draw_at(frame, area, protect, SNOW_ORIGIN.elapsed().as_secs_f64());
}

fn draw_at(frame: &mut Frame, area: Rect, protect: Option<Rect>, elapsed_secs: f64) {
    if area.width < 4 || area.height < 3 {
        return;
    }

    let expected_bg = Theme::bg_with_opacity();
    let w = f64::from(area.width);
    let h = f64::from(area.height);
    let count = ((usize::from(area.width) * usize::from(area.height)) / 48).clamp(8, 70);

    let buf = frame.buffer_mut();

    for i in 0..count {
        let seed = (i as u64 + 1).wrapping_mul(0x517c_c1b7_2722_0a95);
        let layer = i % 3;
        let (speed, glyph, fg) = match layer {
            // Far layer: slow, subtle tiny dots
            0 => (1.5, "·", Color::Rgb(105, 118, 140)),
            // Mid layer: medium soft snow dots
            1 => (2.6, "•", Color::Rgb(155, 172, 198)),
            // Near layer: delicate snowflakes
            _ => {
                let sym = if hash_u64(seed ^ 7).is_multiple_of(2) {
                    "❄"
                } else {
                    "*"
                };
                (3.8, sym, Color::Rgb(210, 224, 245))
            }
        };

        let x0 = unit_f64(seed ^ 1) * w;
        let y0 = unit_f64(seed ^ 2) * h;
        let sway_amp = 0.8 + unit_f64(seed ^ 3) * 1.8;
        let sway_freq = 0.4 + unit_f64(seed ^ 4) * 0.6;
        let phase = unit_f64(seed ^ 5) * std::f64::consts::TAU;

        let fy = (y0 + elapsed_secs * speed).rem_euclid(h);
        let fx = (x0 + (elapsed_secs * sway_freq + phase).sin() * sway_amp).rem_euclid(w);

        let px = area.x + (fx as u16).min(area.width - 1);
        let py = area.y + (fy as u16).min(area.height - 1);

        if protect.is_some_and(|p| p.contains(Position::new(px, py))) {
            continue;
        }
        if let Some(cell) = buf.cell_mut((px, py)) {
            // Only paint on untouched empty background cells so text, selected
            // rows, borders, and surface pills stay 100% crisp.
            if cell.symbol() == " " && cell.bg == expected_bg {
                cell.set_symbol(glyph);
                cell.set_fg(fg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::Paragraph;
    use ratatui::Terminal;

    #[test]
    fn december_date_check_turns_off_on_january_first() {
        // 2026-11-30 23:59:59 UTC
        assert!(!is_december_utc_secs(1_796_083_199));
        // 2026-12-01 00:00:00 UTC
        assert!(is_december_utc_secs(1_796_083_200));
        // 2026-12-25 12:00:00 UTC
        assert!(is_december_utc_secs(1_798_200_000));
        // 2026-12-31 23:59:59 UTC
        assert!(is_december_utc_secs(1_798_761_599));
        // 2027-01-01 00:00:00 UTC
        assert!(!is_december_utc_secs(1_798_761_600));
    }

    #[test]
    fn snow_draws_only_on_empty_background_cells_and_preserves_text() {
        let mut terminal = Terminal::new(TestBackend::new(60, 20)).unwrap();
        let bg = Theme::bg_with_opacity();
        terminal
            .draw(|frame| {
                let area = frame.area();
                frame.render_widget(
                    ratatui::widgets::Block::default().style(Style::default().bg(bg)),
                    area,
                );
                frame.render_widget(
                    Paragraph::new("Ever Dream - Nightwish"),
                    Rect::new(0, 0, 30, 1),
                );
                draw_at(frame, area, None, 1.5);
            })
            .unwrap();

        let buf = terminal.backend().buffer();
        let row0: String = (0..22).map(|x| buf[(x, 0)].symbol()).collect();
        assert_eq!(row0, "Ever Dream - Nightwish");

        let flakes = (0..20)
            .flat_map(|y| (0..60).map(move |x| buf[(x, y)].symbol()))
            .filter(|&s| matches!(s, "·" | "•" | "❄" | "*"))
            .count();
        assert!(flakes > 0, "expected snowflakes on empty background cells");
    }
}
