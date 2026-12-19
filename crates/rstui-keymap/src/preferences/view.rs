use super::{Mode, ShortcutPreferences};
use rstui_core::{Buffer, Color, Modifier, Position, Rect, Style, Widget};
use std::fmt::{self, Write};

/// Style patches for a shortcut settings pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutStyle {
    /// Body and footnotes.
    pub normal: Style,
    /// Map name and search.
    pub heading: Style,
    /// Selected shortcut.
    pub selection: Style,
    /// User overrides.
    pub modified: Style,
}
impl Default for ShortcutStyle {
    fn default() -> Self {
        Self {
            normal: Style::new(),
            heading: Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            selection: Style::new().add_modifier(Modifier::REVERSED),
            modified: Style::new().fg(Color::Yellow),
        }
    }
}

struct Column<'a> {
    area: Rect,
    style: Style,
    buf: &'a mut Buffer,
}
impl Write for Column<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        // Keep the remaining logical width even when the buffer clips a run.
        let start = self.area.x;
        let capacity = self.area.right() - start;
        let bytes = &text.as_bytes()[..text.len().min(usize::from(capacity))];
        if bytes.iter().all(|b| (b' '..=b'~').contains(b)) {
            self.area.x = self
                .buf
                .set_str_clipped(
                    Position::new(start, self.area.y),
                    capacity,
                    text,
                    self.style,
                )
                .x;
        } else {
            let skip = self.buf.area().left().saturating_sub(start);
            let cells = self
                .buf
                .row_slice_mut(self.area.y, start..start + bytes.len() as u16);
            let mut cells = cells.iter_mut();
            for ch in text.chars().take(bytes.len()) {
                if self.area.x - start >= skip {
                    if let Some(cell) = cells.next() {
                        cell.symbol = if ch.is_control() { ' ' } else { ch };
                        cell.apply_style(self.style);
                    }
                }
                self.area.x += 1;
            }
        }
        self.area.width -= self.area.x - start;
        Ok(())
    }
}

impl ShortcutPreferences {
    pub(super) fn body(&self, area: Rect) -> Rect {
        let header = u16::from(area.height > 2);
        let footer = if self.editing() {
            2
        } else {
            u16::from(area.height > 1)
        };
        Rect::new(
            area.x,
            area.y.saturating_add(header),
            area.width,
            area.height.saturating_sub(header + footer),
        )
    }
    pub(super) fn start(&self, height: u16) -> usize {
        let page = usize::from(height);
        self.selected
            .saturating_sub(page / 2)
            .min(self.len().saturating_sub(page))
    }

    fn header(&self, area: Rect, buf: &mut Buffer) {
        let style = self.style.normal.patch(self.style.heading);
        buf.set_style(area, style);
        let mut out = Column {
            area,
            style: Style::new(),
            buf,
        };
        let caption = match self.mode {
            Mode::Search => "Find",
            Mode::Append if !self.quote => "Add alternative",
            Mode::Record if !self.quote => "Replace",
            Mode::Append | Mode::Record => "Literal key",
            Mode::Browse => "Shortcuts",
        };
        let _ = write!(out, "{caption}  {}  ", self.profile);
        if !self.query.is_empty() || self.mode == Mode::Search {
            let _ = write!(out, "/{}  ", self.query);
        }
        if self.modified_only {
            let _ = out.write_str("Modified  ");
        }
        let _ = write!(
            out,
            "{}/{}",
            if self.is_empty() {
                0
            } else {
                self.selected + 1
            },
            self.len()
        );
        for held in self.held.pressed() {
            if out.area.width == 0 {
                break;
            }
            let _ = out.write_str("  ");
            let _ = held.chord.write_display(&mut out);
        }
    }
}

impl Widget for &ShortcutPreferences {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let body = self.body(area);
        if body.y > area.y {
            self.header(Rect::new(area.x, area.y, area.width, 1), buf)
        }
        let start = self.start(body.height);
        let scope = if area.width >= 52 { 15 } else { 0 };
        let desc = if area.width >= 80 { area.width / 3 } else { 0 };
        let label = (area.width.saturating_sub(2 + scope + desc) / 2).min(38);
        for (n, &index) in self.visible[start..]
            .iter()
            .take(usize::from(body.height))
            .enumerate()
        {
            let row = &self.rows[index];
            let y = body.y.saturating_add(n as u16);
            let selected = start + n == self.selected;
            let mut style = self.style.normal;
            if row.modified {
                style = style.patch(self.style.modified)
            }
            if selected {
                style = style.patch(self.style.selection)
            }
            buf.set_style(Rect::new(body.x, y, body.width, 1), style);
            let mut x = body.x;
            let mut column = |w: u16, text: &str| {
                let width = w.min(body.right().saturating_sub(x));
                if width != 0 {
                    let area = Rect::new(
                        x,
                        y,
                        width.saturating_sub(u16::from(w > 2 && w != u16::MAX)),
                        1,
                    );
                    let _ = Column {
                        area,
                        style: Style::new(),
                        buf,
                    }
                    .write_str(text);
                    x += width;
                }
            };
            column(
                2,
                match (selected, row.modified) {
                    (true, true) => ">*",
                    (true, false) => "> ",
                    (false, true) => " *",
                    _ => "  ",
                },
            );
            column(label, &self.labels[row.label.clone()]);
            column(scope, row.scope.unwrap_or("global"));
            column(desc, row.name);
            column(
                u16::MAX,
                if row.keys.is_empty() {
                    "Disabled"
                } else {
                    &self.labels[row.keys.clone()]
                },
            );
        }
        if self.is_empty() && !body.is_empty() {
            "No matching shortcuts".render(body, buf);
        }
        let foot = Rect::new(
            area.x,
            body.bottom(),
            area.width,
            area.bottom().saturating_sub(body.bottom()),
        );
        if let Some(draft) = self.recording() {
            draft.render(foot, buf)
        } else if !foot.is_empty() {
            let hint = match self.mode {
                Mode::Search => "Type to search   Enter apply   Esc clear",
                _ => {
                    "Enter edit  Space add  / find  Tab changed  F2 map  Backspace reset  Esc exit"
                }
            };
            let _ = Column {
                area: foot,
                style: self.style.normal,
                buf,
            }
            .write_str(hint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_clipping_and_controls_match_the_scalar_writer() {
        use rstui_core::Modifier;
        for origin in [0, 3, u16::MAX - 7] {
            for width in 0..21 {
                let x = origin.saturating_sub(2u16);
                let clip = Rect::new(origin, 3, 13, 2);
                let style = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
                let area = Rect::new(x, 3, width, 1);
                for parts in [
                    ["A\0\t\né", "⌘Q λ", "π\u{7f}\u{85}"],
                    ["A", "BCDEFGHIJKLMNOPQRST", "X"],
                    ["⌘A β", "π", "abc"],
                ] {
                    let mut want = Buffer::empty(clip);
                    want.paint_region(clip, '•', Style::new().bg(Color::Blue));
                    let mut actual = want.clone();
                    let mut col = Column {
                        area,
                        buf: &mut actual,
                        style,
                    };
                    let mut pos = x;
                    for text in parts {
                        col.write_str(text).unwrap();
                        for ch in text.chars() {
                            if pos >= area.right() {
                                break;
                            }
                            want.set_cell(
                                Position::new(pos, area.y),
                                if ch.is_control() { ' ' } else { ch },
                                style,
                            );
                            pos += 1;
                        }
                        assert_eq!(pos, col.area.x);
                    }
                    assert_eq!(actual.cells(), want.cells());
                }
            }
        }
    }
}
