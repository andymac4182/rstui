//! Crop fenced diagrams without materialising a 512-row terminal.
//! Retain only marked cells and reconstruct a single full-width row at a
//! time. Even the blank space within a diagram carries its default colors.
use super::{DIAGRAM_MAX_ROWS, DiagramKind};
use crate::inline_vec::InlineVec;
use crate::raster_cache::Target;
use crate::{JsonCanvas, Mermaid, Structurizr};
use rstui_core::{Cell, Position, Rect, Style};

#[derive(Default)]
struct Mark {
    at: Position,
    ch: char,
    style: Style,
}

#[derive(Default)]
struct Ink {
    marks: InlineVec<Mark, 1024>,
}

impl Target for Ink {
    fn set_cell(&mut self, at: Position, ch: char, style: Style) {
        self.marks.push(Mark { at, ch, style });
    }
}

impl Ink {
    fn rows(&mut self, width: u16, mut visit: impl FnMut(&[Cell])) {
        let marks = &mut self.marks;
        // The ordinary diagram emitters already visit the surface in
        // row order. Preserve patch order if a painter revisits a cell.
        let key = |m: &Mark| (m.at.y, m.at.x);
        if !marks.is_sorted_by_key(key) {
            marks.sort_by_key(key);
        }
        let mut first = DIAGRAM_MAX_ROWS;
        let mut last = 0;
        for run in marks.chunk_by(|a, b| a.at == b.at) {
            let m = &run[run.len() - 1];
            if m.at.x < width && m.at.y < DIAGRAM_MAX_ROWS && !m.ch.is_whitespace() {
                first = first.min(m.at.y);
                last = last.max(m.at.y);
            }
        }
        if first > last {
            visit(&[]);
            return;
        }
        let mut row = InlineVec::<_, 400>::filled(Cell::EMPTY, usize::from(width));
        let mut i = marks.partition_point(|m| m.at.y < first);
        for y in first..=last {
            row.fill(Cell::EMPTY);
            while let Some(m) = marks.get(i).filter(|m| m.at.y == y) {
                if let Some(cell) = row.get_mut(usize::from(m.at.x)) {
                    cell.symbol = m.ch;
                    cell.apply_style(m.style);
                }
                i += 1;
            }
            visit(&row);
        }
    }
}

#[inline(never)]
pub(super) fn rows(source: &str, kind: DiagramKind, width: u16, visit: impl FnMut(&[Cell])) {
    if width == 0 {
        return;
    }
    let mut ink = Ink::default();
    let area = Rect::new(0, 0, width, DIAGRAM_MAX_ROWS);
    match kind {
        DiagramKind::Mermaid => Mermaid::new(source).paint(area, &mut ink),
        DiagramKind::Structurizr => Structurizr::new(source).paint(area, &mut ink),
        DiagramKind::JsonCanvas => JsonCanvas::new(source).paint_diagram(area, &mut ink),
    }
    ink.rows(width, visit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Buffer, Color, Widget};

    #[test]
    fn crops_after_applying_overlapping_strokes_and_ignores_outside_marks() {
        let mut ink = Ink::default();
        let ink_blue = Style::new().fg(Color::Blue);
        let bg = Style::new().bg(Color::Yellow);
        ink.set_cell(Position::new(1, 9), 'q', ink_blue);
        ink.set_cell(Position::new(4, 1), 'x', ink_blue);
        ink.set_cell(Position::new(3, 5), '#', ink_blue);
        ink.set_cell(Position::new(1, 9), ' ', bg);
        ink.set_cell(Position::new(3, 5), '§', bg);
        let mut count = 0;
        ink.rows(4, |row| {
            count += 1;
            assert_eq!(row.len(), 4);
            assert_eq!(row[3].symbol, '§');
            assert_eq!(row[3].fg, Color::Blue);
            assert_eq!(row[3].bg, Color::Yellow);
        });
        assert_eq!(count, 1);
    }

    #[test]
    fn trimmed_rows_match_rendering_into_a_full_buffer() {
        for (kind, src) in [
            (
                DiagramKind::Mermaid,
                "graph TD\nA[α] -->|run| B{ok}\nB --> A\nstyle B fill:#ff0",
            ),
            (
                DiagramKind::Mermaid,
                "pie title Pie\n\"hi\": 13\n\"empty\": 10",
            ),
            (DiagramKind::Mermaid, ""),
            (
                DiagramKind::Structurizr,
                "workspace {\nmodel {\na = person \"User\"\nb = softwareSystem \"App\"\na -> b \"Opens\"\n}\n}",
            ),
            (
                DiagramKind::JsonCanvas,
                r#"{"nodes":[{"type":"text","id":"a","text":"Item","x":27,"y":8,"width":7,"height":4}]}"#,
            ),
        ] {
            for width in [1, 7, 47, 400, 411] {
                let area = Rect::new(0, 0, width, DIAGRAM_MAX_ROWS);
                let mut buf = Buffer::empty(area);
                match kind {
                    DiagramKind::Mermaid => Mermaid::new(src).render(area, &mut buf),
                    DiagramKind::Structurizr => Structurizr::new(src).render(area, &mut buf),
                    DiagramKind::JsonCanvas => JsonCanvas::new(src).render(area, &mut buf),
                }
                let cells = buf.cells();
                let w = usize::from(width);
                let start = cells
                    .iter()
                    .position(|c| !c.symbol.is_whitespace())
                    .map(|i| i / w);
                let end = cells
                    .iter()
                    .rposition(|c| !c.symbol.is_whitespace())
                    .map(|i| i / w);
                let mut n = 0;
                rows(src, kind, width, |row| {
                    if let Some(first) = start {
                        let left = (first + n) * w;
                        assert_eq!(row, &cells[left..left + w]);
                    } else {
                        assert!(row.is_empty());
                    }
                    n += 1;
                });
                assert_eq!(n, 1 + end.unwrap_or(0) - start.unwrap_or(0));
            }
        }
    }
}
