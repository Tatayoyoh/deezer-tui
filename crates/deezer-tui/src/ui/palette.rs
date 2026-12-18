use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph};

use crate::client::{RowsKind, ViewState};
use crate::i18n::t;
use crate::theme::Theme;
use crate::ui::common;
use crate::ui::sidebar::SidebarItem;

/// Visual grouping for entries shown in the `Ctrl+P` command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteGroup {
    Section,
    Playlist,
    Action,
}

impl PaletteGroup {
    fn title(self) -> &'static str {
        let s = t();
        match self {
            Self::Section => s.palette_group_sections,
            Self::Playlist => s.palette_group_playlists,
            Self::Action => s.palette_group_actions,
        }
    }
}

/// What activating a command palette row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    Navigate(SidebarItem),
    OpenPlaylist { playlist_id: String },
    StartFlow,
    OpenQueue,
    OpenEqualizer,
    OpenThemes,
    OpenSettings,
    OpenHelp,
    ToggleSidebar,
}

/// One selectable item in the command palette.
#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub group: PaletteGroup,
    pub label: String,
    pub shortcut: &'static str,
    pub action: PaletteAction,
}

/// Build the full list of entries available in the current state, then filter
/// and rank them against `query`.
pub fn filtered_entries(view: &ViewState, query: &str) -> Vec<PaletteEntry> {
    let s = t();
    let mut all = Vec::new();

    // 1. Navigation sections
    for item in SidebarItem::all(view.is_offline) {
        let label = match item {
            SidebarItem::Search => s.tab_search.trim().to_string(),
            SidebarItem::Favorites(cat) => {
                format!(
                    "{} › {}",
                    s.tab_favorites.trim(),
                    s.favorites_category_label(cat)
                )
            }
            SidebarItem::Explore(cat) => {
                format!(
                    "{} › {}",
                    s.tab_explore.trim(),
                    s.explore_category_label(cat)
                )
            }
            SidebarItem::Offline(cat) => {
                format!(
                    "{} › {}",
                    s.tab_offline.trim(),
                    s.offline_category_label(cat)
                )
            }
        };
        let shortcut = if item == SidebarItem::Search { "/" } else { "" };
        all.push(PaletteEntry {
            group: PaletteGroup::Section,
            label,
            shortcut,
            action: PaletteAction::Navigate(item),
        });
    }

    // 2. User playlists (already fetched by daemon or requested on Ctrl+P)
    if !view.is_offline {
        for pl in &view.playlists {
            all.push(PaletteEntry {
                group: PaletteGroup::Playlist,
                label: format!("♪ {}", pl.title),
                shortcut: "",
                action: PaletteAction::OpenPlaylist {
                    playlist_id: pl.playlist_id.clone(),
                },
            });
        }
    }

    // 3. Quick actions
    if !view.is_offline {
        all.push(PaletteEntry {
            group: PaletteGroup::Action,
            label: s.flow.to_string(),
            shortcut: "f",
            action: PaletteAction::StartFlow,
        });
    }
    all.push(PaletteEntry {
        group: PaletteGroup::Action,
        label: s.waiting_list.trim().to_string(),
        shortcut: "w",
        action: PaletteAction::OpenQueue,
    });
    all.push(PaletteEntry {
        group: PaletteGroup::Action,
        label: s.settings_equalizer.to_string(),
        shortcut: "e",
        action: PaletteAction::OpenEqualizer,
    });
    all.push(PaletteEntry {
        group: PaletteGroup::Action,
        label: s.settings_themes.to_string(),
        shortcut: "",
        action: PaletteAction::OpenThemes,
    });
    if view.layout_mode.is_modern() {
        all.push(PaletteEntry {
            group: PaletteGroup::Action,
            label: s.help_toggle_sidebar.to_string(),
            shortcut: "Ctrl+B",
            action: PaletteAction::ToggleSidebar,
        });
    }
    all.push(PaletteEntry {
        group: PaletteGroup::Action,
        label: s.settings.trim().to_string(),
        shortcut: "Ctrl+O",
        action: PaletteAction::OpenSettings,
    });
    all.push(PaletteEntry {
        group: PaletteGroup::Action,
        label: s.settings_shortcuts.to_string(),
        shortcut: "?",
        action: PaletteAction::OpenHelp,
    });

    let trimmed = query.trim();
    if trimmed.is_empty() {
        return all;
    }

    let needle = trimmed.to_lowercase();
    let mut scored: Vec<(i32, usize, PaletteEntry)> = all
        .into_iter()
        .enumerate()
        .filter_map(|(ord, entry)| score_entry(&entry, &needle).map(|score| (score, ord, entry)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, entry)| entry).collect()
}

/// Score a palette entry against a lowercased query, matching both the entry
/// label and its displayed `[GROUP]` prefix (e.g. typing `"playlist"` or
/// `"playlist metal"` finds user playlists).
fn score_entry(entry: &PaletteEntry, needle_lower: &str) -> Option<i32> {
    let full = format!("{} {}", entry.group.title(), entry.label);
    let mut tokens = needle_lower.split_whitespace();
    let first = tokens.next()?;
    if tokens.peekable().peek().is_none() {
        let label_score = fuzzy_score(&entry.label, first).map(|s| s + 20);
        let full_score = fuzzy_score(&full, first);
        return match (label_score, full_score) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
    }

    // Multi-word query: every whitespace-separated token must match the full
    // searchable text (`group + label`), e.g. "playlist metal".
    let mut total = 0_i32;
    for tok in needle_lower.split_whitespace() {
        let s = fuzzy_score(&entry.label, tok)
            .map(|v| v + 20)
            .or_else(|| fuzzy_score(&full, tok))?;
        total += s;
    }
    Some(total)
}

/// Simple case-insensitive fuzzy match score (higher is better, `None` = no match).
fn fuzzy_score(haystack: &str, needle_lower: &str) -> Option<i32> {
    let hay = haystack.to_lowercase();
    if hay.starts_with(needle_lower) {
        return Some(300);
    }
    if let Some(pos) = hay.find(needle_lower) {
        return Some(220 - (pos as i32).min(100));
    }
    // Subsequence match
    let mut chars = needle_lower.chars().peekable();
    let mut gaps = 0_i32;
    let mut started = false;
    for ch in hay.chars() {
        if chars.peek() == Some(&ch) {
            chars.next();
            started = true;
            if chars.peek().is_none() {
                return Some(120 - gaps.min(100));
            }
        } else if started {
            gaps += 1;
        }
    }
    None
}

/// Draw the centered floating Command Palette overlay (`Ctrl+P`).
pub fn draw(frame: &mut Frame, view: &ViewState, query: &str, selected: usize) {
    let s = t();
    let entries = filtered_entries(view, query);
    let area = frame.area();
    let width = (area.width * 62 / 100).clamp(44, 72).min(area.width);
    let height = (area.height * 65 / 100)
        .clamp(12, 24)
        .min(area.height.saturating_sub(2));
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 3;
    let modal_area = Rect {
        x,
        y,
        width,
        height,
    };

    frame.render_widget(Clear, modal_area);
    let count_hint = format!(" {} ", entries.len());
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Theme::border_focused())
        .style(Style::default().bg(Theme::surface()))
        .title(s.palette_title)
        .title_style(Theme::title())
        .title_top(Line::from(Span::styled(count_hint, Theme::dim())).alignment(Alignment::Right));

    let inner = block.inner(modal_area);
    frame.render_widget(block, modal_area);
    view.record_modal(modal_area);

    if inner.width < 6 || inner.height < 4 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2), // Search prompt + divider
            Constraint::Min(2),    // Results list
            Constraint::Length(1), // Footer hint
        ])
        .split(inner);

    // Search prompt
    let prompt_row = Rect {
        height: 1,
        ..chunks[0]
    };
    let input_span = if query.is_empty() {
        Span::styled(s.palette_placeholder, Theme::dim().bg(Theme::surface()))
    } else {
        Span::styled(
            query,
            Theme::text()
                .bg(Theme::surface())
                .add_modifier(Modifier::BOLD),
        )
    };
    let prompt_line = Line::from(vec![
        Span::styled(
            " › ",
            Style::default()
                .fg(Theme::primary())
                .bg(Theme::surface())
                .add_modifier(Modifier::BOLD),
        ),
        input_span,
    ]);
    frame.render_widget(Paragraph::new(prompt_line), prompt_row);

    let max_cursor = prompt_row.width.saturating_sub(1);
    let cursor_x = prompt_row.x + (3 + query.chars().count() as u16).min(max_cursor);
    frame.set_cursor_position(Position::new(cursor_x, prompt_row.y));

    if chunks[0].height >= 2 {
        let sep = Rect {
            y: chunks[0].y + 1,
            height: 1,
            ..chunks[0]
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                "─".repeat(sep.width as usize),
                Theme::border().bg(Theme::surface()),
            )),
            sep,
        );
    }

    // Results list
    let list_area = chunks[1];
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                s.palette_no_matches,
                Theme::dim().bg(Theme::surface()),
            ))
            .alignment(Alignment::Center),
            list_area,
        );
    } else {
        let selected_idx = selected.min(entries.len() - 1);
        let (content_area, sb_track) = common::split_list_scrollbar(list_area, 0, entries.len());
        let row_w = content_area.width as usize;

        let items: Vec<ListItem> = entries
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let is_sel = i == selected_idx;
                let prefix = if is_sel { " ▸ " } else { "   " };
                let group_tag = format!("[{}] ", entry.group.title());
                let right = if entry.shortcut.is_empty() {
                    String::new()
                } else {
                    format!(" {} ", entry.shortcut)
                };
                let left_max = row_w.saturating_sub(prefix.chars().count() + right.chars().count());
                let raw_left = format!("{group_tag}{}", entry.label);
                let left: String = if raw_left.chars().count() > left_max && left_max > 1 {
                    format!(
                        "{}…",
                        raw_left.chars().take(left_max - 1).collect::<String>()
                    )
                } else {
                    raw_left
                };
                let used = prefix.chars().count() + left.chars().count() + right.chars().count();
                let pad = row_w.saturating_sub(used);

                if is_sel {
                    ListItem::new(Line::from(vec![
                        Span::styled(prefix, Theme::highlight()),
                        Span::styled(left, Theme::highlight()),
                        Span::styled(" ".repeat(pad), Theme::highlight()),
                        Span::styled(right, Theme::highlight()),
                    ]))
                } else {
                    let group_len = group_tag.chars().count();
                    let label_part: String = left.chars().skip(group_len).collect();
                    let group_part: String = left.chars().take(group_len).collect();
                    ListItem::new(Line::from(vec![
                        Span::styled(prefix, Theme::dim().bg(Theme::surface())),
                        Span::styled(group_part, Theme::dim().bg(Theme::surface())),
                        Span::styled(label_part, Theme::text().bg(Theme::surface())),
                        Span::styled(" ".repeat(pad), Style::default().bg(Theme::surface())),
                        Span::styled(right, Theme::shortcut_key().bg(Theme::surface())),
                    ]))
                }
            })
            .collect();

        let mut list_state = ListState::default().with_selected(Some(selected_idx));
        let list = List::new(items).style(Style::default().bg(Theme::surface()));
        frame.render_stateful_widget(list, content_area, &mut list_state);
        if let Some(track) = sb_track {
            common::draw_list_scrollbar(frame, track, list_state.offset(), entries.len());
        }
        view.record_rows(
            content_area,
            0,
            list_state.offset(),
            entries.len(),
            RowsKind::Modal,
        );
    }

    // Footer hints
    let footer = Line::from(vec![
        Span::styled(" ↑/↓", Theme::shortcut_key().bg(Theme::surface())),
        Span::styled("  ", Theme::dim().bg(Theme::surface())),
        Span::styled("Enter", Theme::shortcut_key().bg(Theme::surface())),
        Span::styled("  ", Theme::dim().bg(Theme::surface())),
        Span::styled("Esc", Theme::shortcut_key().bg(Theme::surface())),
    ]);
    frame.render_widget(Paragraph::new(footer), chunks[2]);
}
