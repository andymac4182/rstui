//! Read-only widget inputs. Keep the lifetime covariant so an owned
//! static label can be used beside a short-lived borrowed model. The
//! associated owned type in `Cow<'a, Line<'a>>` would force invariance.

use std::borrow::Borrow;
use std::ops::Deref;

#[derive(Debug)]
pub(crate) enum WidgetData<'a, T, B: ?Sized = T> {
    Owned(T),
    Borrowed(&'a B),
}

impl<T: Clone, B: ?Sized> Clone for WidgetData<'_, T, B> {
    fn clone(&self) -> Self {
        match self {
            Self::Owned(value) => Self::Owned(value.clone()),
            Self::Borrowed(value) => Self::Borrowed(value),
        }
    }
}

impl<T: Default, B: ?Sized> Default for WidgetData<'_, T, B> {
    fn default() -> Self {
        Self::Owned(T::default())
    }
}

impl<T: Borrow<B>, B: ?Sized> Deref for WidgetData<'_, T, B> {
    type Target = B;

    fn deref(&self) -> &B {
        match self {
            Self::Owned(value) => value.borrow(),
            Self::Borrowed(value) => value,
        }
    }
}

/// A builder can own projected items or borrow the reducer's prepared slice.
pub(crate) type Items<'a, T> = WidgetData<'a, Vec<T>, [T]>;

impl<'a, T> IntoIterator for &'a Items<'_, T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: PartialEq> PartialEq for Items<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}
impl<T: Eq> Eq for Items<'_, T> {}

impl<T: Clone> Items<'_, T> {
    pub(crate) fn push(&mut self, item: T) {
        if let Self::Borrowed(rows) = self {
            let mut items = Vec::with_capacity(rows.len() + 1);
            items.extend_from_slice(rows);
            *self = Self::Owned(items);
        }
        if let Self::Owned(items) = self {
            items.push(item);
        }
    }
}

use rstui_core::{Alignment, Buffer, Line, Position, Rect, Style};

/// A title or card row. Plain borrowed labels need no span vector.
#[derive(Debug, Clone)]
pub(crate) enum Caption<'a> {
    Text(&'a str),
    Padded(&'a str),
    Parts(&'a [&'a str]),
    Rich(WidgetData<'a, Line<'a>>),
}

impl<'a> Caption<'a> {
    pub(crate) fn rich(line: impl Into<Line<'a>>) -> Self {
        Self::Rich(WidgetData::Owned(line.into()))
    }

    pub(crate) fn width(&self) -> usize {
        match self {
            Self::Text(text) => text.chars().count(),
            Self::Padded(text) => text.chars().count() + 2,
            Self::Rich(line) => line.width(),
            Self::Parts(parts) => parts.iter().map(|text| text.chars().count()).sum(),
        }
    }

    pub(crate) fn clipped_width(&self, limit: u16) -> u16 {
        let limit = usize::from(limit);
        match self {
            Self::Text(text) => text.chars().take(limit).count() as u16,
            Self::Parts(parts) => parts.iter().flat_map(|p| p.chars()).take(limit).count() as u16,
            _ => self.width().min(limit) as u16,
        }
    }

    // Paint glyphs only. Filling the row would recolour the border or card.
    pub(crate) fn paint(&self, buf: &mut Buffer, row: Rect, base: Style, align: Option<Alignment>) {
        self.paint_with_overlay(buf, row, base, align, Style::new());
    }

    pub(crate) fn paint_with_overlay(
        &self,
        buf: &mut Buffer,
        row: Rect,
        base: Style,
        align: Option<Alignment>,
        overlay: Style,
    ) -> u16 {
        let alignment = match self {
            Self::Rich(line) => align.map(|fallback| line.alignment.unwrap_or(fallback)),
            _ => align,
        };
        let mut x = row.x;
        if let Some(a @ (Alignment::Right | Alignment::Center)) = alignment {
            let slack = row.width - self.clipped_width(row.width);
            x = x.saturating_add(if a == Alignment::Right {
                slack
            } else {
                slack / 2
            });
        }
        let mut draw = |text: &str, style: Style| {
            for ch in text.chars() {
                if x >= row.right() {
                    return false;
                }
                buf.set_cell(Position::new(x, row.y), ch, style);
                x += 1;
            }
            x < row.right()
        };
        match self {
            Self::Text(text) => {
                draw(text, base.patch(overlay));
            }
            Self::Padded(text) => {
                let style = base.patch(overlay);
                if draw(" ", style) && draw(text, style) {
                    draw(" ", style);
                }
            }
            Self::Parts(parts) => {
                let style = base.patch(overlay);
                for text in *parts {
                    if !draw(text, style) {
                        break;
                    }
                }
            }
            Self::Rich(line) => {
                let style = base.patch(line.style);
                for span in &line.spans {
                    if !draw(&span.content, style.patch(span.style).patch(overlay)) {
                        break;
                    }
                }
            }
        }
        x
    }
}
