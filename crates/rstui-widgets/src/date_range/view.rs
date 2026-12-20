use super::{DateRangeField, DateRangeHit, DateRangeState, MINUTES_PER_DAY};
use crate::{DatePicker, TimePicker};
use rstui_core::{Buffer, Modifier, Position, Rect, Style, Widget};

use DateRangeField::{End, EndTime, Start, StartTime};

/// A pair of [`DatePicker`] fields, with optional [`TimePicker`] fields.
/// Allow 35 columns for dates, or 49 for times. Narrow views stack the
/// endpoints on two lines. With only one narrow row, the current endpoint
/// stays visible. Paint this control after the surrounding form because
/// an open panel can extend beyond the field area.
#[derive(Debug, Clone, Copy)]
pub struct DateRangePicker<'a> {
    state: &'a DateRangeState,
    first_weekday: u32,
    focused: bool,
    style: Style,
    focus: Style,
    interval: Style,
    selected: Style,
}

impl<'a> DateRangePicker<'a> {
    /// Borrow the caller's selection, focus and available months.
    #[must_use]
    pub fn new(state: &'a DateRangeState) -> Self {
        Self {
            state,
            first_weekday: 0,
            focused: true,
            style: Style::new(),
            focus: Style::new().add_modifier(Modifier::REVERSED),
            interval: Style::new().add_modifier(Modifier::UNDERLINED),
            selected: Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD),
        }
    }
    /// Set the first column of each week. Sunday is zero.
    #[must_use]
    pub fn first_weekday(mut self, day: u32) -> Self {
        self.first_weekday = day % 7;
        self
    }
    /// Hide focus emphasis and the current drop-down on blur.
    #[must_use]
    pub fn focused(mut self, yes: bool) -> Self {
        self.focused = yes;
        self
    }
    /// Style the fields and their labels.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }
    /// Style the currently focused field.
    #[must_use]
    pub fn focus_style(mut self, style: Style) -> Self {
        self.focus = style;
        self
    }
    /// Style the inclusive interval in the displayed month.
    #[must_use]
    pub fn range_style(mut self, style: Style) -> Self {
        self.interval = style;
        self
    }
    /// Style the highlighted day or minute in the open panel.
    #[must_use]
    pub fn selected_style(mut self, style: Style) -> Self {
        self.selected = style;
        self
    }

    fn width(self) -> u16 {
        if self.state.selected.times.is_some() {
            23
        } else {
            16
        }
    }

    /// Preferred height in a form of the given width.
    #[must_use]
    pub fn height(self, width: u16) -> u16 {
        if width >= self.width() * 2 + 3 { 1 } else { 2 }
    }

    fn row(self, area: Rect, end: bool) -> Rect {
        if area.is_empty() {
            return Rect::ZERO;
        }
        let w = self.width();
        let (x, y) = if self.height(area.width) == 1 {
            (area.x + u16::from(end) * (w + 3), area.y)
        } else if area.height >= 2 {
            (area.x, area.y + u16::from(end))
        } else if self.state.field.end() == end {
            (area.x, area.y)
        } else {
            return Rect::ZERO;
        };
        Rect::new(x, y, w.min(area.width), 1)
    }

    /// Visible rectangle of one field, excluding the label.
    #[must_use]
    pub fn field_rect(self, area: Rect, field: DateRangeField) -> Rect {
        let row = self.row(area, field.end());
        let timed = self.state.selected.times.is_some();
        if row.is_empty() || (field.time() && !timed) {
            return Rect::ZERO;
        }
        let label = if row.width >= self.width() { 5 } else { 0 };
        let single = timed && row.width < 18;
        if single {
            let show_time = self.state.field.end() == field.end() && self.state.field.time();
            if show_time != field.time() {
                return Rect::ZERO;
            }
        }
        let (offset, width) = if field.time() {
            (if single { 0 } else { label + 12 }, 6)
        } else {
            (label, 11)
        };
        Rect::new(
            row.x.saturating_add(offset),
            row.y,
            width.min(row.width.saturating_sub(offset)),
            1,
        )
    }

    fn active(self, field: DateRangeField) -> bool {
        self.focused && self.state.field == field
    }

    fn date(self, field: DateRangeField) -> DatePicker<'static> {
        let v = self.state.selected;
        let (day, _) = v.point(field.end());
        let m = self.state.month(day);
        DatePicker::new(m.year, m.month, m.day_count, m.weekday_of_first)
            .selected(Some(m.ordinal(day)))
            .day_range(
                m.ordinal(v.start.max(m.first_day)),
                m.ordinal(v.end.min(m.last())),
                self.interval,
            )
            .first_weekday(self.first_weekday)
            .open(self.active(field) && self.state.is_open())
            .focused(self.active(field))
            .style(self.style)
            .focus_style(self.focus)
            .selected_style(self.selected)
    }
    fn time(self, field: DateRangeField, rect: Rect, screen: Rect) -> TimePicker<'static> {
        let (_, minute) = self.state.selected.point(field.end());
        let step = self.state.step;
        let index = usize::from(minute / step);
        let mut picker = TimePicker::new(minute)
            .range(0, MINUTES_PER_DAY - 1)
            .step_min(step)
            .highlight(index)
            .focused(self.active(field))
            .style(self.style)
            .focus_style(self.focus)
            .selected_style(self.selected);
        if self.active(field) && self.state.is_open() {
            picker = picker.open(true);
            let count = usize::from((MINUTES_PER_DAY - 1) / step) + 1;
            let h = usize::from(picker.panel_in(rect, screen).height);
            picker = picker.offset(index.saturating_sub(h / 2).min(count.saturating_sub(h)));
        }
        picker
    }

    /// Resolve the open panel before the underlying fields. Use the same
    /// screen rectangle as the drawing buffer, including its origin.
    #[must_use]
    pub fn hit(self, area: Rect, screen: Rect, pos: Position) -> Option<DateRangeHit> {
        if !screen.contains(pos) {
            return None;
        }
        let field = self.state.field;
        if self.focused && self.state.is_open() {
            let rect = self.field_rect(area, field);
            if field.time() {
                let t = self.time(field, rect, screen);
                if t.panel_in(rect, screen).contains(pos) {
                    return Some(
                        t.minute_at_in(rect, screen, pos)
                            .map_or(DateRangeHit::Panel, DateRangeHit::Minute),
                    );
                }
            } else {
                let d = self.date(field);
                if d.panel_in(rect, screen).contains(pos) {
                    let m = self.state.month(self.state.selected.point(field.end()).0);
                    return Some(
                        d.day_at(rect, screen, pos)
                            .map_or(DateRangeHit::Panel, |n| {
                                DateRangeHit::Day(m.first_day + i64::from(n - 1))
                            }),
                    );
                }
            }
        }
        [Start, StartTime, End, EndTime]
            .into_iter()
            .find(|&f| self.field_rect(area, f).contains(pos))
            .map(DateRangeHit::Field)
    }

    fn paint(self, field: DateRangeField, area: Rect, buf: &mut Buffer) {
        let rect = self.field_rect(area, field);
        if rect.is_empty() {
            return;
        }
        if field.time() {
            self.time(field, rect, buf.area()).render(rect, buf);
        } else {
            self.date(field).render(rect, buf);
        }
    }
}
impl Widget for DateRangePicker<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        for end in [false, true] {
            let row = self.row(area, end);
            if row.is_empty() {
                continue;
            }
            buf.paint_region(row, ' ', self.style);
            if row.width >= self.width() {
                buf.set_str(row.position(), if end { "To" } else { "From" }, self.style);
            }
        }
        for field in [Start, StartTime, End, EndTime] {
            if field != self.state.field {
                self.paint(field, area, buf);
            }
        }
        self.paint(self.state.field, area, buf);
    }
}
