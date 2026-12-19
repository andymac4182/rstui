use super::FormArray;
use crate::{GeneratedForm, Paragraph};
use rstui_core::{
    Alignment, Buffer, Color, Modifier, Position, Rect, Style, Widget, format_inline,
};
use std::ops::Range;

/// The selected item or a field in its editor. Pass both parts to
/// [FormArray::focus] after a click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArrayHit {
    /// Stable row ID.
    pub item: u64,
    /// Local field ID, absent for a click on a row label.
    pub field: Option<u64>,
}

/// A window of item labels and the active [GeneratedForm]. On narrow
/// screens a single current-item header replaces the list. Navigate with
/// Page Up and Page Down through [FormArray::key].
#[derive(Clone, Copy)]
pub struct RepeatableForm<'a> {
    array: &'a FormArray,
    width: u16,
    label: u16,
    compact: bool,
    focused: bool,
    normal: Style,
    active: Style,
}
impl<'a> RepeatableForm<'a> {
    /// Follow the selected editor and show up to 24 columns of row labels.
    #[must_use]
    pub fn new(array: &'a FormArray) -> Self {
        Self {
            array,
            width: 24,
            label: 18,
            compact: false,
            focused: true,
            normal: Style::new(),
            active: Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        }
    }
    /// Preferred sidebar width. Zero always uses the compact header.
    #[must_use]
    pub fn sidebar(mut self, width: u16) -> Self {
        self.width = width;
        self
    }
    /// Preferred width for field labels in the active editor.
    #[must_use]
    pub fn label_width(mut self, width: u16) -> Self {
        self.label = width;
        self
    }
    /// Use one line per field, hiding hints and feedback.
    #[must_use]
    pub fn compact(mut self, yes: bool) -> Self {
        self.compact = yes;
        self
    }
    /// Show or hide the control focus indicator.
    #[must_use]
    pub fn focused(mut self, yes: bool) -> Self {
        self.focused = yes;
        self
    }
    /// Base and selection styles for items and field labels.
    #[must_use]
    pub fn styles(mut self, normal: Style, active: Style) -> Self {
        self.normal = normal;
        self.active = active;
        self
    }

    /// Visible item labels, editor rectangle and range of label indices.
    /// Layout is independent of the number of fields in unselected rows.
    #[must_use]
    pub fn layout(self, area: Rect) -> (Rect, Rect, Range<usize>) {
        let (x, y) = (area.x, area.y);
        let (w, h) = (area.right() - x, area.bottom() - y);
        if w == 0 || h == 0 || self.array.is_empty() {
            return (Rect::default(), Rect::default(), 0..0);
        }
        if w < 44 || self.width == 0 {
            let row = self.array.selected;
            return (
                Rect::new(x, y, w, 1),
                Rect::new(x, y + 1, w, h - 1),
                row..row + 1,
            );
        }
        let side = self.width.min(w / 2);
        let count = usize::from(h).min(self.array.len());
        let first = self
            .array
            .selected
            .saturating_sub(count / 2)
            .min(self.array.len() - count);
        (
            Rect::new(x, y, side, h),
            Rect::new(x + side + 1, y, w - side - 1, h),
            first..first + count,
        )
    }

    fn editor(self, item: u64) -> GeneratedForm<'a> {
        GeneratedForm::new(&self.array.rows[&item].form)
            .label_width(self.label)
            .focused(self.focused)
            .styles(self.normal, self.active)
            .compact(self.compact)
    }

    /// Use exactly the same window for pointer input as for drawing.
    #[must_use]
    pub fn hit_test(self, area: Rect, pos: Position) -> Option<ArrayHit> {
        let (labels, editor, window) = self.layout(area);
        if labels.contains(pos) {
            let i = window.start + usize::from(pos.y - labels.y);
            if i >= window.end {
                return None;
            }
            return Some(ArrayHit {
                item: self.array.ids()[i],
                field: None,
            });
        }
        let item = self.array.selected()?;
        if !editor.contains(pos) {
            return None;
        }
        let field = self.editor(item).hit_test(editor, pos)?;
        Some(ArrayHit {
            item,
            field: Some(field),
        })
    }
}

impl Widget for RepeatableForm<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let Some(chosen) = self.array.selected() else {
            return;
        };
        let (labels, editor, range) = self.layout(area);
        for (y, index) in (labels.top()..labels.bottom()).zip(range) {
            let id = self.array.order[index];
            let label = &self.array.rows[&id].label;
            let row = Rect::new(labels.x, y, labels.width, 1);
            let style = if id == chosen {
                self.normal.patch(self.active)
            } else {
                self.normal
            };
            let mark = if id == chosen { "› " } else { "  " };
            let number = format_inline!("{}  ", index + 1);
            Paragraph::render_runs(
                [(mark, style), (number.as_str(), style), (label, style)].into_iter(),
                Alignment::Left,
                None,
                row,
                buf,
            );
        }
        if !editor.is_empty() {
            self.editor(chosen).render(editor, buf);
        }
    }
}
