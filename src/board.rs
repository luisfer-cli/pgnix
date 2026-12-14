use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    symbols::Marker,
    widgets::{
        Paragraph, Widget,
        canvas::{Canvas, Line as CanvasLine},
    },
};
use shakmaty::{Chess, Color, File as ChessFile, Position, Rank, Role, Square};

use crate::{Annotations, Arrow, Theme};

pub(crate) fn board_metrics(area: Rect) -> Option<(u16, u16, u16, u16)> {
    let (square_width, square_height) = (5, 3);
    let (width, height) = (square_width * 8, square_height * 8);
    (area.width >= width && area.height >= height).then(|| {
        (
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            square_width,
            square_height,
        )
    })
}

pub(crate) fn square_rect(area: Rect, file: u16, display_rank: u16) -> Option<Rect> {
    let (x0, y0, square_width, square_height) = board_metrics(area)?;
    Some(Rect {
        x: x0 + file * square_width,
        y: y0 + display_rank * square_height,
        width: square_width,
        height: square_height,
    })
}

pub(crate) struct Board<'a> {
    pub(crate) position: &'a Chess,
    pub(crate) annotations: &'a Annotations,
    pub(crate) theme: &'a Theme,
    pub(crate) flipped: bool,
}

impl Widget for Board<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if board_metrics(area).is_none() {
            Paragraph::new("Amplía la terminal para mostrar el tablero").render(area, buf);
            return;
        }

        for display_rank in 0..8u16 {
            for file in 0..8u16 {
                let rank = if self.flipped {
                    display_rank as u32
                } else {
                    7 - display_rank as u32
                };
                let board_file = if self.flipped { 7 - file } else { file };
                let Some(square_area) = square_rect(area, file, display_rank) else {
                    continue;
                };
                let background = if (rank + board_file as u32).is_multiple_of(2) {
                    self.theme.dark_square
                } else {
                    self.theme.light_square
                };
                let style = Style::default().bg(background);
                let fill = " ".repeat(square_area.width as usize);
                for row in 0..square_area.height {
                    buf.set_string(square_area.x, square_area.y + row, &fill, style);
                }
            }
        }
        for mark in &self.annotations.squares {
            let (x, y) = square_center_oriented(area, mark.square, self.flipped);
            let style = Style::default().fg(self.theme.annotation(mark.color));
            for (dx, dy) in [(-2, -1), (2, -1), (-2, 1), (2, 1)] {
                buf.set_string((x + dx) as u16, (y + dy) as u16, "+", style);
            }
        }
        for arrow in &self.annotations.arrows {
            draw_arrow(buf, area, arrow, self.theme, self.flipped);
        }
        for display_rank in 0..8u16 {
            for file in 0..8u16 {
                let rank = if self.flipped {
                    display_rank as u32
                } else {
                    7 - display_rank as u32
                };
                let file = if self.flipped { 7 - file } else { file };
                let square = Square::from_coords(ChessFile::new(file as u32), Rank::new(rank));
                if let Some(piece) = self.position.board().piece_at(square)
                    && let Some(square_area) = square_rect(area, file, display_rank)
                {
                    draw_piece(buf, square_area, piece.color, piece.role, self.theme);
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn square_center(area: Rect, square: Square) -> (i32, i32) {
    square_center_oriented(area, square, false)
}

pub(crate) fn square_center_oriented(area: Rect, square: Square, flipped: bool) -> (i32, i32) {
    let algebraic = square.to_string();
    let bytes = algebraic.as_bytes();
    let file = u16::from(bytes[0] - b'a');
    let rank = u16::from(bytes[1] - b'1');
    let (x, y, width, height) = board_metrics(area).expect("board area was validated");
    let display_file = if flipped { 7 - file } else { file };
    let display_rank = if flipped { rank } else { 7 - rank };
    (
        i32::from(x + display_file * width + width / 2),
        i32::from(y + display_rank * height + height / 2),
    )
}

pub(crate) fn draw_arrow(
    buf: &mut Buffer,
    area: Rect,
    arrow: &Arrow,
    theme: &Theme,
    flipped: bool,
) {
    if arrow.from == arrow.to {
        return;
    }
    let (start_x, start_y) = square_center_oriented(area, arrow.from, flipped);
    let (end_x, end_y) = square_center_oriented(area, arrow.to, flipped);
    let x1 = f64::from(start_x - i32::from(area.x));
    let y1 = f64::from(area.height - 1) - f64::from(start_y - i32::from(area.y));
    let x2 = f64::from(end_x - i32::from(area.x));
    let y2 = f64::from(area.height - 1) - f64::from(end_y - i32::from(area.y));
    // Terminal cells are roughly twice as tall as they are wide.
    let dx = x2 - x1;
    let dy = (y2 - y1) * 2.0;
    let length = dx.hypot(dy);
    let (ux, uy) = (dx / length, dy / length);
    // Stop short of square centers to keep arrowheads visible beside pieces.
    let tip_x = x2 - ux * 1.5;
    let tip_y = y2 - uy * 0.75;
    let base_x = tip_x - ux * 2.0;
    let base_y = tip_y - uy;
    let color = theme.annotation(arrow.color);
    let mut overlay = Buffer::empty(area);
    Canvas::default()
        .marker(Marker::Braille)
        .x_bounds([0.0, f64::from(area.width - 1)])
        .y_bounds([0.0, f64::from(area.height - 1)])
        .paint(|ctx| {
            for (x1, y1, x2, y2) in [
                (x1, y1, tip_x, tip_y),
                (tip_x, tip_y, base_x - uy, base_y + ux * 0.5),
                (tip_x, tip_y, base_x + uy, base_y - ux * 0.5),
            ] {
                ctx.draw(&CanvasLine {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                });
            }
        })
        .render(area, &mut overlay);
    // Merge only painted glyphs so the checkerboard's background is preserved.
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            let cell = &overlay[(x, y)];
            if cell.symbol() != " " && cell.symbol() != "\u{2800}" {
                buf.set_string(x, y, cell.symbol(), Style::default().fg(color));
            }
        }
    }
}

pub(crate) fn piece_symbol(color: Color, role: Role) -> char {
    let letter = match role {
        Role::King => 'K',
        Role::Queen => 'Q',
        Role::Rook => 'R',
        Role::Bishop => 'B',
        Role::Knight => 'N',
        Role::Pawn => 'P',
    };
    if color == Color::White {
        letter
    } else {
        letter.to_ascii_lowercase()
    }
}

pub(crate) fn draw_piece(buf: &mut Buffer, area: Rect, color: Color, role: Role, theme: &Theme) {
    let style = if color == Color::White {
        Style::default()
            .fg(theme.white_piece)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.black_piece)
    };
    buf.set_string(
        area.x + area.width / 2,
        area.y + area.height / 2,
        piece_symbol(color, role).to_string(),
        style,
    );
}
