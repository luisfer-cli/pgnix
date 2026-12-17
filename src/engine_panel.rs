use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Block, Borders, Paragraph, Wrap},
};

use crate::{engine::Engine, theme::Theme};

pub(crate) fn draw_horizontal(frame: &mut Frame, area: Rect, engine: &Engine, theme: &Theme) {
    if area.width < 10 || area.height < 2 {
        return;
    }
    let lines = if !engine.variations.is_empty() {
        engine
            .variations
            .iter()
            .enumerate()
            .map(|(index, variation)| {
                let marker = if index == engine.selected_line {
                    "▶ "
                } else {
                    "  "
                };
                let style = if index == engine.selected_line {
                    Style::default()
                        .fg(theme.title)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.status)
                };
                Line::styled(format!("{marker}{variation}"), style)
            })
            .collect::<Vec<_>>()
    } else if engine.principal_variation.is_empty() {
        vec![
            Line::from(engine.status.clone()),
            Line::from("Esperando variation…"),
        ]
    } else {
        vec![
            Line::from(format!(
                "{} · {}",
                engine.evaluation.as_deref().unwrap_or("…"),
                engine.status
            )),
            Line::from(format!("PV: {}", engine.principal_variation.join("  "))),
        ]
    };
    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().fg(theme.status))
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .title(" Variante of the engine ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(theme.border)),
            ),
        area,
    );
}
