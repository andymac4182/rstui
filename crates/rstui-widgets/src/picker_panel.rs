//! Shared screen geometry for anchored date, time and option panels.

use crate::Block;
use rstui_core::{Position, Rect};

/// Prefer the gap below the field. Flip above when necessary and use
/// the larger gap if neither fits. A wide calendar can slide left.
pub(crate) fn place(field: Rect, screen: Rect, width: u16, height: u16) -> Rect {
    if height == 0 || width == 0 || !screen.intersects(field) {
        return Rect::ZERO;
    }
    let below = screen.bottom().saturating_sub(field.bottom());
    let above = field.top().saturating_sub(screen.top());
    let (y, h) = if height <= below || (above < height && below >= above) {
        (field.bottom(), height.min(below))
    } else {
        let h = height.min(above);
        (field.top() - h, h)
    };
    if h == 0 {
        return Rect::ZERO;
    }
    let w = width.min(screen.width);
    let x = field.x.clamp(screen.left(), screen.right() - w);
    Rect::new(x, y, w, h)
}

pub(crate) fn list(field: Rect, screen: Rect, rows: u16, block: Option<&Block<'_>>) -> Rect {
    if rows == 0 {
        return Rect::ZERO;
    }
    place(
        field,
        screen,
        field.width,
        rows.saturating_add(vertical_frame(block)),
    )
}

pub(crate) fn vertical_frame(block: Option<&Block<'_>>) -> u16 {
    block.map_or(0, |block| {
        let probe = Rect::new(0, 0, 1, u16::MAX);
        probe.height - block.inner(probe).height
    })
}

pub(crate) fn item(
    panel: Rect,
    block: Option<&Block<'_>>,
    pos: Position,
    offset: usize,
    len: usize,
) -> Option<usize> {
    let rect = block.map_or(panel, |block| block.inner(panel));
    if !rect.contains(pos) {
        return None;
    }
    let row = offset.checked_add(usize::from(pos.y - rect.y))?;
    (row < len).then_some(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Calendar, DatePicker, Select, TimePicker};
    use rstui_core::{Buffer, Cell, Color, Style, Widget};

    #[test]
    fn list_paint_and_hits_agree_above_below_and_when_clipped() {
        for screen in [
            Rect::new(5, 2, 20, 18),
            Rect::new(10, 20, 20, 6),
            Rect::new(65510, 65521, 25, 14),
        ] {
            for y in screen.top()..screen.bottom() {
                let field = Rect::new(screen.x + 2, y, 9, 1);
                let time = TimePicker::new(60)
                    .step_min(15)
                    .offset(4)
                    .open(true)
                    .block(Block::bordered());
                let menu = Select::new(["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"])
                    .offset(2)
                    .open(true)
                    .block(Block::bordered());
                assert_eq!(menu.panel_in(field, screen), time.panel_in(field, screen));
                let mut a = Buffer::empty(screen);
                let mut b = Buffer::empty(screen);
                time.clone().render(field, &mut a);
                menu.clone().render(field, &mut b);
                let panel = time.panel_in(field, screen);
                assert!(!panel.intersects(field));
                let inner = Block::bordered().inner(panel);
                for pos in screen.positions() {
                    let minute = time.minute_at_in(field, screen, pos);
                    let item = menu.option_at(field, screen, pos);
                    if inner.contains(pos) {
                        let row = usize::from(pos.y - inner.y);
                        assert_eq!(minute, Some(60 + row as u16 * 15));
                        assert_eq!(item, Some(2 + row));
                        let label =
                            format!("{:02}:{:02}", (60 + row * 15) / 60, (60 + row * 15) % 60);
                        let shown: String = a
                            .row_slice(pos.y, inner.x..inner.x + 5)
                            .iter()
                            .map(|c| c.symbol)
                            .collect();
                        assert_eq!(shown, label);
                        assert_eq!(
                            b.get((inner.x, pos.y).into()).unwrap().symbol,
                            (b'2' + row as u8) as char
                        );
                    } else {
                        assert_eq!((minute, item), (None, None));
                    }
                }
            }
        }
    }

    #[test]
    fn rotated_date_panel_slides_left_and_ignores_gutters() {
        let screen = Rect::new(4, 6, 30, 14);
        let field = Rect::new(23, 19, 11, 1);
        let mark = Style::new().bg(Color::Green);
        let selection = Style::new().bg(Color::Red);
        for weekday in 0..7 {
            let picker = DatePicker::new(2028, 2, 29, 2)
                .first_weekday(weekday)
                .open(true)
                .day_range(27, 35, mark)
                .selected(Some(28))
                .selected_style(selection)
                .block(Block::bordered());
            let panel = picker.panel_in(field, screen);
            assert_eq!(panel.bottom(), field.y);
            assert_eq!(panel.right(), screen.right());
            let cal = Calendar::new(2028, 2, 29, 2)
                .first_weekday(weekday)
                .block(Block::bordered());
            let mut b = Buffer::filled(screen, Cell::new('#'));
            picker.clone().render(field, &mut b);
            let mut hits = [0; 30];
            for pos in screen.positions() {
                let hit = picker.day_at(field, screen, pos);
                assert_eq!(hit, cal.day_at(panel, pos));
                if let Some(day) = hit {
                    hits[day as usize] += 1;
                    let cell = b.get(pos).unwrap();
                    let tens = (pos.x - panel.x - 1) % 3 == 0;
                    let ch = if tens && day < 10 {
                        ' '
                    } else {
                        char::from_digit(if tens { day / 10 } else { day % 10 }, 10).unwrap()
                    };
                    assert_eq!(cell.symbol, ch);
                    assert_eq!(
                        cell.bg,
                        match day {
                            28 => Color::Red,
                            27 | 29 => Color::Green,
                            _ => Color::Reset,
                        }
                    );
                }
            }
            assert_eq!(hits[1..], [2; 29]);
        }
    }

    #[test]
    fn clipped_cells_and_extreme_offsets_are_total() {
        let edge = Rect::new(65532, 65528, 3, 7);
        let mut b = Buffer::empty(edge);
        Calendar::new(i32::MAX, 99, 100, u32::MAX).render(edge, &mut b);
        let field = Rect::new(65532, 65528, 3, 1);
        let menu = Select::new(["A", "B"]).open(true).offset(usize::MAX);
        let time = TimePicker::new(0).open(true).offset(usize::MAX);
        for pos in edge.positions() {
            assert!(menu.option_at(field, edge, pos).is_none());
            assert!(time.minute_at_in(field, edge, pos).is_none());
        }
        assert!(menu.panel_in(field, Rect::ZERO).is_empty());
        assert!(menu.panel_in(field, field).is_empty());
    }
}
