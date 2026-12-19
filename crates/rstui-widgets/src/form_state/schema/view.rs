use super::{FieldKind, FormModel};
use crate::{Checkbox, FieldFeedback, Input, MaskedInput, Paragraph};
use rstui_core::{Alignment, Buffer, Color, Modifier, Position, Rect, Style, Widget};

/// A visible field and its label, control and feedback regions. All
/// coordinates are absolute, even if the drawing buffer is partly clipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldPlacement {
    /// Stable ID.
    pub id: u64,
    /// Label and required mark.
    pub label: Rect,
    /// Interactive control.
    pub control: Rect,
    /// Optional help or validation row. Empty in compact mode.
    pub feedback: Rect,
}

/// Build the active step from a [`FormModel`]. Inputs and feedback share
/// the same metadata as [`crate::ErrorSummary`]. The visible range follows
/// keyboard focus, even with thousands of controls on a single step.
#[derive(Clone, Copy)]
pub struct GeneratedForm<'a> {
    form: &'a FormModel,
    label: u16,
    top: usize,
    compact: bool,
    focused: bool,
    normal: Style,
    active: Style,
}
impl<'a> GeneratedForm<'a> {
    /// Show labels, current values and a feedback line for every input.
    #[must_use]
    pub fn new(form: &'a FormModel) -> Self {
        Self {
            form,
            label: 18,
            top: 0,
            compact: false,
            focused: true,
            normal: Style::new(),
            active: Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        }
    }
    /// Desired label width including the gap. Capped at half the available width.
    #[must_use]
    pub fn label_width(mut self, width: u16) -> Self {
        self.label = width;
        self
    }
    /// Preferred offset relative to the current step. Kept in range and
    /// adjusted to reveal focus when the form is active.
    #[must_use]
    pub fn offset(mut self, top: usize) -> Self {
        self.top = top;
        self
    }
    /// Use one row per control. Show errors with [`crate::ErrorSummary`].
    #[must_use]
    pub fn compact(mut self, yes: bool) -> Self {
        self.compact = yes;
        self
    }
    /// Turn off the input cursor and allow independent scrolling.
    #[must_use]
    pub fn focused(mut self, yes: bool) -> Self {
        self.focused = yes;
        self
    }
    /// Base and active label styles.
    #[must_use]
    pub fn styles(mut self, normal: Style, active: Style) -> Self {
        self.normal = normal;
        self.active = active;
        self
    }
    fn window(&self, area: Rect) -> (usize, usize, u16) {
        let range = self.form.visible();
        let height = area.bottom().saturating_sub(area.y);
        let stride = if self.compact || height < 2 { 1 } else { 2 };
        let count = if area.is_empty() {
            0
        } else {
            usize::from(height / stride).min(range.len())
        };
        let mut top = self.top.min(range.len() - count);
        if self.focused && count > 0 {
            if let Some(target) = self
                .form
                .focused_index()
                .map(|i| self.form.position(i))
                .filter(|i| range.contains(i))
            {
                let focus = target - range.start;
                top = top.min(focus).max((focus + 1).saturating_sub(count));
            }
        }
        (range.start + top, count, stride)
    }
    fn entries(self, area: Rect) -> impl Iterator<Item = (usize, FieldPlacement)> + 'a {
        let (start, count, stride) = self.window(area);
        let width = area.right().saturating_sub(area.x);
        let label = self.label.min(width / 2);
        (0..count).map(move |n| {
            let i = self.form.item_index(start + n);
            let y = area.y + n as u16 * stride;
            let control = Rect::new(area.x + label, y, width - label, 1);
            (
                i,
                FieldPlacement {
                    id: self.form.items[i].spec.id,
                    label: Rect::new(area.x, y, label.saturating_sub(1), 1),
                    control,
                    feedback: Rect::new(control.x, y + 1, control.width, stride - 1),
                },
            )
        })
    }
    /// Borrow the visible geometry without materializing a rectangle list.
    pub fn fields(self, area: Rect) -> impl Iterator<Item = FieldPlacement> + 'a {
        self.entries(area).map(|(_, field)| field)
    }
    /// Hit either row of a visible control by stable ID.
    #[must_use]
    pub fn hit_test(self, area: Rect, pos: Position) -> Option<u64> {
        if !area.contains(pos) {
            return None;
        }
        let (start, count, stride) = self.window(area);
        let i = usize::from((pos.y - area.y) / stride);
        (i < count).then(|| self.form.items[self.form.item_index(start + i)].spec.id)
    }
}
impl Widget for GeneratedForm<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let form = self.form;
        for (i, rect) in self.entries(area) {
            let item = &form.items[i];
            let meta = &form.state.fields()[i];
            let focused = self.focused && form.state.focused() == Some(rect.id);
            let style = if focused {
                self.normal.patch(self.active)
            } else {
                self.normal
            };
            let mark = if item.spec.required { "* " } else { "  " };
            Paragraph::render_runs(
                [(mark, style), (meta.label(), style)].into_iter(),
                Alignment::Left,
                None,
                rect.label,
                buf,
            );
            let edit = &item.edit;
            match &item.spec.kind {
                FieldKind::Toggle => Checkbox::plain("")
                    .checked(edit.value() == "true")
                    .focused(focused)
                    .render(rect.control, buf),
                FieldKind::Masked => MaskedInput::new(edit)
                    .focused(focused)
                    .render(rect.control, buf),
                FieldKind::Choice(_) => {
                    let value = if edit.is_empty() {
                        "Choose"
                    } else {
                        edit.value()
                    };
                    Paragraph::render_runs(
                        [("‹ ", style), (value, style), (" ›", style)].into_iter(),
                        Alignment::Left,
                        None,
                        rect.control,
                        buf,
                    );
                }
                _ => Input::new(edit).focused(focused).render(rect.control, buf),
            }
            if !rect.feedback.is_empty() {
                FieldFeedback::new(meta)
                    .hint(&item.spec.hint)
                    .render(rect.feedback, buf);
            }
        }
    }
}
