//! Paint scalar values directly into the visible run of terminal cells.

use super::CellValue;
use rstui_core::Cell;

#[inline]
pub(super) fn value(cells: &mut [Cell], skip: usize, value: CellValue<'_>) {
    match value {
        CellValue::Integer(n) => integer(cells, skip, n),
        CellValue::Empty => {}
        other => other.with_text(|s| {
            // Inspect only the visible prefix. Long borrowed descriptions
            // must not turn a short ASCII cell into a whole-record scan.
            let bytes = &s.as_bytes()[..cells.len().min(s.len())];
            if skip == 0 && bytes.is_ascii() {
                for (cell, &byte) in cells.iter_mut().zip(bytes) {
                    cell.symbol = if byte.is_ascii_control() {
                        ' '
                    } else {
                        char::from(byte)
                    };
                }
            } else {
                for (cell, ch) in cells.iter_mut().zip(s.chars().skip(skip)) {
                    cell.symbol = if ch.is_control() { ' ' } else { ch };
                }
            }
        }),
    }
}

/// Fill from the least significant visible digit. Handle a clipped sign
/// independently. `unsigned_abs` also represents the magnitude of i64::MIN.
#[inline]
fn integer(cells: &mut [Cell], skip: usize, n: i64) {
    let signed = usize::from(n < 0);
    let mut n = n.unsigned_abs();
    let digits = n.checked_ilog10().unwrap_or(0) as usize + 1;
    let len = digits + signed;
    if skip >= len || cells.is_empty() {
        return;
    }
    let visible = cells.len().min(len - skip);
    let clipped = len - skip - visible;
    let sign = skip == 0 && signed == 1;
    if sign {
        cells[0].symbol = '-';
    }
    if clipped > 0 {
        n /= 10_u64.pow(clipped as u32);
    }
    for cell in cells[usize::from(sign)..visible].iter_mut().rev() {
        cell.symbol = char::from(b'0' + (n % 10) as u8);
        n /= 10;
    }
}

/// Column coordinates relative to a clipped row. Resolve the pinned
/// intervals and column IDs once. The general projection also handles
/// very wide displays, trees and rows with overlays.
#[derive(Clone, Copy, Default)]
pub(super) struct ColumnRun {
    pub index: usize,
    pub id: u64,
    pub start: u16,
    pub width: u16,
    pub skip: u16,
}

pub(super) struct Row<'a> {
    pub source: &'a dyn super::CellSource,
    pub row: usize,
    pub selected: Option<&'a std::ops::RangeInclusive<usize>>,
    pub active: Option<usize>,
    pub style: super::TableStyle,
}

impl Row<'_> {
    #[inline]
    pub fn patch(&self, column: u64, index: usize) -> rstui_core::Style {
        let mut style = self.source.style(self.row, column);
        if self.selected.is_some_and(|range| range.contains(&index)) {
            style = style.patch(self.style.range);
        }
        if self.active == Some(index) {
            style = style.patch(self.style.active);
        }
        style
    }
    pub fn paint(&self, row: &mut [Cell], columns: &[ColumnRun]) {
        for col in columns {
            let from = usize::from(col.start);
            let cells = &mut row[from..from + usize::from(col.width)];
            let patch = self.patch(col.id, col.index);
            if patch != rstui_core::Style::new() {
                for cell in &mut *cells {
                    cell.apply_style(patch);
                }
            }
            value(
                cells,
                usize::from(col.skip),
                self.source.cell(self.row, col.id),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Color, Style};

    #[test]
    fn matches_the_public_formatter_for_every_clipping_boundary() {
        let original = *Cell::new('x').apply_style(Style::new().bg(Color::Blue));
        let check = |v: CellValue<'_>| {
            v.with_text(|text| {
                for skip in (0..=24).chain([usize::MAX]) {
                    for width in 0..=24 {
                        let mut actual = [original; 24];
                        let mut expected = actual;
                        for (c, ch) in expected[..width].iter_mut().zip(text.chars().skip(skip)) {
                            c.symbol = if ch.is_control() { ' ' } else { ch };
                        }
                        value(&mut actual[..width], skip, v);
                        assert_eq!(actual, expected, "{v:?}, offset {skip}, width {width}");
                    }
                }
            })
        };
        for n in [0, 1, -1, i64::MIN, i64::MAX] {
            check(CellValue::Integer(n));
        }
        for p in 0..=18 {
            let n = 10_i64.pow(p);
            for value in [n - 1, n, n + 1, -n + 1, -n, -n - 1] {
                check(CellValue::Integer(value));
            }
        }
        for v in [
            CellValue::Text("A\tλ日本語👋"),
            CellValue::Date(4, "Thu"),
            CellValue::Text("a\tZ\n\x7fhiλ"),
            CellValue::Number(1.23),
            CellValue::Boolean(false),
            CellValue::Empty,
        ] {
            check(v);
        }
    }
}
