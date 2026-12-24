//! Shared terminal styles for the panel UI, matching the rex-ssh palette.

use ratatui::style::{Color, Modifier, Style};

pub fn title() -> Style {
    Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)
}

pub fn text() -> Style {
    Style::default()
}

pub fn muted() -> Style {
    Style::default().fg(Color::DarkGray)
}

pub fn secondary() -> Style {
    Style::default().fg(Color::Gray)
}

pub fn accent() -> Style {
    Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)
}

pub fn active_filter() -> Style {
    Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD)
}

pub fn hovered() -> Style {
    Style::default().fg(Color::Cyan)
}

pub fn selected() -> Style {
    Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)
}

pub fn border() -> Style {
    Style::default().fg(Color::DarkGray)
}

pub fn form_focus() -> Style {
    Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)
}

pub fn button(focused: bool, disabled: bool) -> Style {
    if disabled {
        muted()
    } else if focused {
        Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Gray)
    }
}

pub fn button_label(focused: bool, disabled: bool) -> Style {
    if disabled {
        muted()
    } else {
        button(focused, disabled).add_modifier(Modifier::UNDERLINED)
    }
}

pub fn warning() -> Style {
    Style::default().fg(Color::Yellow)
}

pub fn error() -> Style {
    Style::default().fg(Color::Red)
}

pub fn success() -> Style {
    Style::default().fg(Color::Green)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Ok,
    Warn,
    Error,
}

pub fn toast(level: ToastLevel) -> Style {
    let color = match level {
        ToastLevel::Info => Color::Gray,
        ToastLevel::Ok => Color::Green,
        ToastLevel::Warn => Color::Yellow,
        ToastLevel::Error => Color::Red,
    };
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}