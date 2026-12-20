//! Date and optional time filters over caller-supplied calendar months.
//!
//! Dates use the same integer axis as [`crate::CalendarEvent`]. Supply the
//! month facts once, including leap days. The controls never read a system
//! clock, convert a time zone or parse a date string.

use crate::event::MINUTES_PER_DAY;
use rstui_core::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::ops::RangeInclusive;

mod view;
pub use view::DateRangePicker;

#[cfg(test)]
mod tests;

/// One entry in a contiguous list of months. The day numbers form an
/// arbitrary axis and can be negative.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarMonth {
    /// Label for the year.
    pub year: i32,
    /// Number from January (1) through December (12).
    pub month: u32,
    /// Number of days provided by the caller, in 1..=31.
    pub day_count: u32,
    /// Sunday is zero, Saturday is six.
    pub weekday_of_first: u32,
    /// Integer day corresponding to the first of this month.
    pub first_day: i64,
}

impl CalendarMonth {
    /// Supply the same facts as [`crate::Calendar::new`] plus a day number.
    #[must_use]
    pub const fn new(
        year: i32,
        month: u32,
        day_count: u32,
        weekday_of_first: u32,
        first_day: i64,
    ) -> Self {
        Self {
            year,
            month,
            day_count,
            weekday_of_first,
            first_day,
        }
    }
    // The constructor of DateRangeState checked this sum.
    fn last(self) -> i64 {
        self.first_day + i64::from(self.day_count - 1)
    }
    fn ordinal(self, day: i64) -> u32 {
        (day - self.first_day) as u32 + 1
    }
}

/// An inclusive selection. Omit the minute pair to select whole days.
/// Minutes use local wall-clock values from 00:00 through 23:59.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DateRangeValue {
    /// First day.
    pub start: i64,
    /// Last day.
    pub end: i64,
    /// Optional first and last minutes on the two boundary days.
    pub times: Option<(u16, u16)>,
}

impl From<RangeInclusive<i64>> for DateRangeValue {
    fn from(days: RangeInclusive<i64>) -> Self {
        let (start, end) = days.into_inner();
        Self {
            start,
            end,
            times: None,
        }
    }
}

impl DateRangeValue {
    /// Is the given local minute included? Whole-day ranges include every
    /// minute of both endpoints. Midnight belongs to the next day.
    #[must_use]
    pub fn contains(self, day: i64, minute: u16) -> bool {
        let (lo, hi) = self.times.unwrap_or((0, MINUTES_PER_DAY - 1));
        minute < MINUTES_PER_DAY
            && (self.start, lo) <= (day, minute)
            && (day, minute) <= (self.end, hi)
    }
    fn point(self, end: bool) -> (i64, u16) {
        let (a, b) = self.times.unwrap_or_default();
        if end { (self.end, b) } else { (self.start, a) }
    }
}

/// Focusable endpoints of a [`DateRangePicker`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateRangeField {
    /// First day.
    Start,
    /// Time on the first day.
    StartTime,
    /// Last day.
    End,
    /// Time on the last day.
    EndTime,
}
impl DateRangeField {
    fn end(self) -> bool {
        matches!(self, Self::End | Self::EndTime)
    }
    fn time(self) -> bool {
        matches!(self, Self::StartTime | Self::EndTime)
    }
}

/// The exact field or entry at a pointer position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateRangeHit {
    /// Toggle a field's drop-down.
    Field(DateRangeField),
    /// Choose a day in the open month.
    Day(i64),
    /// Choose a minute from the open list.
    Minute(u16),
    /// A non-interactive cell within the overlay, such as the month header.
    Panel,
}

/// Editing state for a date range with optional times. Month lookup is
/// logarithmic. Navigation, hit testing and paint reuse the initial storage.
///
/// ```
/// use rstui_widgets::{CalendarMonth,DateRangeState};
/// use rstui_core::KeyCode;
/// let months = [CalendarMonth::new(2028,2,29,2,1), CalendarMonth::new(2028,3,31,3,30)];
/// let mut range = DateRangeState::new(months,28..=30).unwrap();
/// assert!(range.set_times(22*60,2*60,15));
/// range.key(KeyCode::Right.into());
/// assert_eq!(range.value().start,29);
/// assert_eq!(range.committed().start,28);
/// range.key(KeyCode::Enter.into());
/// assert!(range.committed().contains(30,60));
/// ```
#[derive(Debug, Clone)]
pub struct DateRangeState {
    months: Vec<CalendarMonth>,
    selected: DateRangeValue,
    saved: Option<DateRangeValue>,
    field: DateRangeField,
    step: u16,
}

impl DateRangeState {
    /// Take the month table and select an inclusive span of days.
    /// Returns `None` for empty, out-of-bounds or reversed input, a gap
    /// in day or weekday numbering, or an invalid month, length or weekday.
    /// Callers supply month lengths appropriate to their calendar.
    pub fn new(months: impl Into<Vec<CalendarMonth>>, days: RangeInclusive<i64>) -> Option<Self> {
        let months = months.into();
        if months.is_empty()
            || months.iter().any(|m| {
                !(1..=12).contains(&m.month)
                    || !(1..=31).contains(&m.day_count)
                    || m.weekday_of_first >= 7
                    || m.first_day
                        .checked_add(i64::from(m.day_count - 1))
                        .is_none()
            })
            || months.windows(2).any(|pair| {
                let (a, b) = (pair[0], pair[1]);
                a.last().checked_add(1) != Some(b.first_day)
                    || (a.weekday_of_first + a.day_count) % 7 != b.weekday_of_first
            })
        {
            return None;
        }
        let selected = days.into();
        let state = Self {
            months,
            selected,
            saved: None,
            field: DateRangeField::Start,
            step: 1,
        };
        state.valid(selected, 1).then_some(state)
    }

    fn valid(&self, range: DateRangeValue, step: u16) -> bool {
        let (a, b) = range.times.unwrap_or_default();
        self.months[0].first_day <= range.start
            && range.end <= self.last()
            && (range.start, a) <= (range.end, b)
            && (1..=MINUTES_PER_DAY).contains(&step)
            && [a, b]
                .into_iter()
                .all(|m| m < MINUTES_PER_DAY && m % step == 0)
    }
    fn last(&self) -> i64 {
        self.months[self.months.len() - 1].last()
    }
    fn index(&self, day: i64) -> usize {
        self.months.partition_point(|m| m.first_day <= day) - 1
    }
    fn month(&self, day: i64) -> CalendarMonth {
        self.months[self.index(day)]
    }

    /// Replace the selection and close the editor. Rejected input leaves
    /// the selection and any pending edits intact. The times must lie on
    /// the step grid starting at midnight and the end cannot precede the start.
    pub fn set(&mut self, value: impl Into<DateRangeValue>, step: u16) -> bool {
        let value = value.into();
        if !self.valid(value, step) {
            return false;
        }
        if value.times.is_none() && self.field.time() {
            self.field = if self.field.end() {
                DateRangeField::End
            } else {
                DateRangeField::Start
            };
        }
        self.step = step;
        self.selected = value;
        self.saved = None;
        true
    }
    /// Enable minute fields on the current days. An earlier time at the
    /// second endpoint is valid when that endpoint is on a later day.
    pub fn set_times(&mut self, from: u16, through: u16, step: u16) -> bool {
        self.set(
            DateRangeValue {
                times: Some((from, through)),
                ..self.selected
            },
            step,
        )
    }
    /// Current range including live keyboard edits.
    #[must_use]
    pub fn value(&self) -> DateRangeValue {
        self.selected
    }
    /// Last accepted range, for queries that run only after confirmation.
    #[must_use]
    pub fn committed(&self) -> DateRangeValue {
        self.saved.unwrap_or(self.selected)
    }
    /// Field that receives navigation keys.
    #[must_use]
    pub fn field(&self) -> DateRangeField {
        self.field
    }
    /// Whether a calendar or time list is visible.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.saved.is_some()
    }
    /// Change focus and open a field, accepting the previous field's edit.
    /// Time fields are unavailable in whole-day mode.
    pub fn open(&mut self, field: DateRangeField) -> bool {
        if field.time() && self.selected.times.is_none() {
            return false;
        }
        if self.field != field || !self.is_open() {
            self.field = field;
            self.saved = Some(self.selected);
        }
        true
    }
    /// Commit the open field. Returns whether the range changed.
    pub fn accept(&mut self) -> bool {
        self.saved.take().is_some_and(|v| v != self.selected)
    }
    /// Close the open field and restore both original endpoints.
    pub fn cancel(&mut self) -> bool {
        if let Some(saved) = self.saved.take() {
            self.selected = saved;
            true
        } else {
            false
        }
    }

    // The moving endpoint pushes the other one only while it crosses it.
    // Reversing direction before confirmation restores the original endpoint.
    fn move_to(&mut self, point: (i64, u16)) {
        let saved = self.committed();
        let (a, b) = if self.field.end() {
            (saved.point(false).min(point), point)
        } else {
            (point, saved.point(true).max(point))
        };
        self.selected = DateRangeValue {
            start: a.0,
            end: b.0,
            times: saved.times.map(|_| (a.1, b.1)),
        };
    }

    /// Apply a [`DateRangePicker::hit`] result. A selection from the
    /// panel commits immediately. Empty cells never click through it.
    pub fn choose(&mut self, hit: DateRangeHit) -> bool {
        let (day, minute) = self.selected.point(self.field.end());
        match hit {
            DateRangeHit::Field(field) if self.is_open() && field == self.field => {
                self.accept();
            }
            DateRangeHit::Field(field) => return self.open(field),
            DateRangeHit::Panel => return self.is_open(),
            DateRangeHit::Day(d)
                if self.is_open()
                    && !self.field.time()
                    && (self.months[0].first_day..=self.last()).contains(&d)
                    && self.index(day) == self.index(d) =>
            {
                self.move_to((d, minute));
                self.accept();
            }
            DateRangeHit::Minute(m)
                if self.is_open()
                    && self.field.time()
                    && m < MINUTES_PER_DAY
                    && m % self.step == 0 =>
            {
                self.move_to((day, m));
                self.accept();
            }
            _ => return false,
        }
        true
    }

    fn advance(&mut self, reverse: bool) -> bool {
        use DateRangeField::*;
        let fields: &[_] = if self.selected.times.is_some() {
            &[Start, StartTime, End, EndTime]
        } else {
            &[Start, End]
        };
        self.accept();
        let at = fields.iter().position(|&f| self.field == f).unwrap_or(0);
        let Some(next) = fields.get(if reverse { at.wrapping_sub(1) } else { at + 1 }) else {
            return false;
        };
        self.field = *next;
        true
    }
    fn shift_day(&self, day: i64, key: KeyCode) -> Option<i64> {
        let index = self.index(day);
        let month = self.months[index];
        let value = match key {
            KeyCode::Home => month.first_day,
            KeyCode::End => month.last(),
            KeyCode::PageUp | KeyCode::PageDown => {
                let next = if key == KeyCode::PageUp {
                    index.saturating_sub(1)
                } else {
                    (index + 1).min(self.months.len() - 1)
                };
                let target = self.months[next];
                target.first_day + i64::from(month.ordinal(day).min(target.day_count) - 1)
            }
            KeyCode::Left => day.saturating_sub(1),
            KeyCode::Right => day.saturating_add(1),
            KeyCode::Up => day.saturating_sub(7),
            KeyCode::Down => day.saturating_add(7),
            _ => return None,
        };
        Some(value.clamp(self.months[0].first_day, self.last()))
    }

    fn shift_minute(&self, m: u16, key: KeyCode) -> Option<u16> {
        let last = (MINUTES_PER_DAY - 1) / self.step * self.step;
        Some(match key {
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Left | KeyCode::Up => m.saturating_sub(self.step),
            KeyCode::Right | KeyCode::Down => m.saturating_add(self.step).min(last),
            KeyCode::PageUp => m.saturating_sub(self.step * 8),
            KeyCode::PageDown => m.saturating_add(self.step * 8).min(last),
            _ => return None,
        })
    }

    /// Arrow keys move by day, week or time step. Page keys switch month
    /// or move eight steps. Home and End jump to the first or last entry.
    /// Enter opens or confirms. Escape cancels. Tab accepts and moves
    /// focus, returning false at either edge so the form can take over.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        if !key.is_press() {
            return false;
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
            && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
        {
            return self
                .advance(key.code == KeyCode::BackTab || key.modifiers == KeyModifiers::SHIFT);
        }
        if !key.modifiers.is_empty() {
            return false;
        }
        if key.code == KeyCode::Esc {
            return self.cancel();
        }
        if key.code == KeyCode::Enter || key.code == KeyCode::Char(' ') {
            if key.kind != KeyEventKind::Repeat {
                if self.is_open() {
                    self.accept();
                } else {
                    self.open(self.field);
                }
            }
            return true;
        }
        let (day, minute) = self.selected.point(self.field.end());
        let next = if self.field.time() {
            self.shift_minute(minute, key.code).map(|m| (day, m))
        } else {
            self.shift_day(day, key.code).map(|d| (d, minute))
        };
        if let Some(point) = next {
            self.open(self.field);
            self.move_to(point);
            true
        } else {
            false
        }
    }
}
