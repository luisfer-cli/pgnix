use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    widgets::{Block, Borders, Paragraph, Wrap},
};

use crate::{engine::Engine, theme::Theme};

pub(crate) fn draw_horizontal(frame: &mut Frame, area: Rect, engine: &Engine, theme: &Theme) {
    if area.width < 10 || area.height < 2 {
        return;
    }
    let pv = if engine.principal_variation.is_empty() {
        "Esperando variante…".to_owned()
    } else {
        engine.principal_variation.join("  ")
    };
    let text = format!("{}  PV: {pv}", score_label(engine));
    frame.render_widget(
        Paragraph::new(text)
            .style(Style::default().fg(theme.status))
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .title(" Variante del motor ")
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(theme.border)),
            ),
        area,
    );
}

fn score_label(engine: &Engine) -> &str {
    engine
        .evaluation
        .as_deref()
        .and_then(|value| value.split(" · ").next())
        .unwrap_or("…")
}
