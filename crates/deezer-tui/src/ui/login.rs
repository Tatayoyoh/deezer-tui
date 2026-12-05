use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph};

use crate::client::{LoginMode, ViewState};
use crate::i18n::t;
use crate::theme::Theme;
use crate::ui::common;

pub fn draw(frame: &mut Frame, view: &ViewState) {
    let area = frame.area();

    // Full-screen dark background
    frame.render_widget(Clear, area);
    frame.render_widget(
        Block::default().style(Style::default().bg(Theme::bg())),
        area,
    );

    // Center the login form vertically
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(25),
            Constraint::Length(14),
            Constraint::Percentage(25),
        ])
        .split(area);

    // Center horizontally
    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(20),
            Constraint::Percentage(60),
            Constraint::Percentage(20),
        ])
        .split(vertical[1]);

    let form_area = horizontal[1];

    if !view.family_profiles.is_empty() {
        view.login_button_area.set(None);
        draw_profiles(frame, view, form_area);
        return;
    }
    view.login_profile_rows.set(None);
    match view.login_mode {
        LoginMode::Button => draw_button_mode(frame, view, form_area),
        LoginMode::ArlInput => {
            view.login_button_area.set(None);
            draw_arl_mode(frame, view, form_area);
        }
    }
}

/// Default login screen: logo + big "Login" button.
fn draw_button_mode(frame: &mut Frame, view: &ViewState, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6), // Logo
            Constraint::Length(2), // Spacing
            Constraint::Length(3), // Button
            Constraint::Length(1), // Spacing
            Constraint::Length(2), // Hint
        ])
        .split(area);

    // Logo
    common::render_logo(frame, chunks[0]);

    // Login button
    let s = t();
    let button_text = if view.login_loading {
        s.login_connecting
    } else {
        s.login_button
    };

    let button_style = if view.login_loading {
        Style::default()
            .fg(Theme::bg())
            .bg(Color::Rgb(100, 100, 100))
    } else {
        Style::default()
            .fg(Color::White)
            .bg(Theme::primary())
            .add_modifier(Modifier::BOLD)
    };

    let button = Paragraph::new(button_text)
        .style(button_style)
        .alignment(Alignment::Center)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(if view.login_loading {
                    Style::default().fg(Color::Rgb(100, 100, 100))
                } else {
                    Style::default().fg(Theme::primary())
                }),
        );
    // Record button area for mouse hit-testing
    view.login_button_area.set(Some(chunks[2]));
    frame.render_widget(button, chunks[2]);

    // Hint / error
    // A Span is a single line (ratatui drops '\n'): build one Line per row.
    let hint_text = if view.login_loading {
        Text::from(Span::styled(
            s.login_connecting,
            Style::default().fg(Color::Cyan),
        ))
    } else if let Some(ref error) = view.login_error {
        let mut lines = vec![Line::styled(
            error.as_str(),
            Style::default().fg(Color::Red),
        )];
        if view.family_profile_retry {
            lines.push(Line::styled(
                format!("p: {}", s.family_profile_title),
                Theme::dim(),
            ));
        }
        Text::from(lines)
    } else {
        Text::from(Span::styled(s.login_hint, Theme::dim()))
    };
    let hint = Paragraph::new(hint_text).alignment(Alignment::Center);
    frame.render_widget(hint, chunks[4]);
}

/// ARL input mode: logo + ARL text field.
fn draw_arl_mode(frame: &mut Frame, view: &ViewState, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6), // Logo
            Constraint::Length(1), // Spacing
            Constraint::Length(3), // Input
            Constraint::Length(1), // Spacing
            Constraint::Length(2), // Hint
        ])
        .split(area);

    // Logo
    common::render_logo(frame, chunks[0]);

    // ARL Input field
    let s = t();
    let input_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Theme::border_focused())
        .title(s.login_arl_title)
        .title_style(Theme::title());

    let input_text = if view.login_input.is_empty() {
        Span::styled(s.login_arl_placeholder, Theme::dim())
    } else {
        let masked: String = "*".repeat(view.login_input.len().min(40));
        let suffix = if view.login_input.len() > 40 {
            format!("... ({})", view.login_input.len())
        } else {
            String::new()
        };
        Span::styled(format!("{masked}{suffix}"), Theme::text())
    };

    let input = Paragraph::new(input_text).block(input_block);
    frame.render_widget(input, chunks[2]);

    // Set cursor position
    let cursor_x = chunks[2].x + 1 + view.login_cursor.min(chunks[2].width as usize - 2) as u16;
    let cursor_y = chunks[2].y + 1;
    frame.set_cursor_position(Position::new(cursor_x, cursor_y));

    // Hint / error
    let hint_text = if view.login_loading {
        Span::styled(s.login_connecting, Style::default().fg(Color::Cyan))
    } else if let Some(ref error) = view.login_error {
        Span::styled(error.as_str(), Style::default().fg(Color::Red))
    } else {
        Span::styled(s.login_arl_hint, Theme::dim())
    };
    let hint = Paragraph::new(hint_text).alignment(Alignment::Center);
    frame.render_widget(hint, chunks[4]);
}

fn draw_profiles(frame: &mut Frame, view: &ViewState, area: Rect) {
    let s = t();
    let chunks = Layout::vertical([Constraint::Min(3), Constraint::Length(2)]).split(area);
    let items: Vec<ListItem> = view
        .family_profiles
        .iter()
        .map(|p| ListItem::new(p.name.as_str()))
        .collect();
    let block = Block::default()
        .borders(Borders::ALL)
        .title(s.family_profile_title);
    let rows = block.inner(chunks[0]);
    let list = List::new(items)
        .block(block)
        .style(Theme::text())
        .highlight_style(
            Style::default()
                .fg(Theme::primary())
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("› ");
    let mut state = ListState::default().with_selected(Some(view.family_profile_selected));
    frame.render_stateful_widget(list, chunks[0], &mut state);
    view.login_profile_rows.set(Some((rows, state.offset())));

    // Esc goes back to the profile in use before Settings → Change profile,
    // or logs out when there is none.
    let esc = if view.family_profile_back().is_some() {
        s.family_profile_esc_back
    } else {
        s.family_profile_esc_logout
    };
    let hint = Line::styled(format!("{} · {esc}", s.family_profile_hint), Theme::dim());
    let text = if view.login_loading {
        Text::from(Line::styled(s.login_connecting, Theme::dim()))
    } else if let Some(ref error) = view.login_error {
        Text::from(vec![
            Line::styled(error.as_str(), Style::default().fg(Color::Red)),
            hint,
        ])
    } else {
        Text::from(hint)
    };
    frame.render_widget(Paragraph::new(text), chunks[1]);
}
