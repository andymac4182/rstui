//! Keyboard and pointer interaction for ordered integer ranges.
//!
//! ```
//! use rstui_widgets::{RangeSlider,RangeState};
//! use rstui_core::{Buffer,Rect,Widget};
//! let mut state = RangeState::new(0, 100, [15, 80]).step(5);
//! state.move_by(2);
//! assert_eq!(state.values(), &[25,80]);
//! let mut buf = Buffer::empty(Rect::new(0, 0, 40, 1));
//! RangeSlider::new(&state).render(buf.area(), &mut buf);
//! ```

use rstui_core::{Buffer, Color, KeyCode, Modifier, Position, Rect, Style, Widget};

/// Ordered thumbs with inclusive integer bounds. Use two handles for a
/// min/max filter, or a larger fixed array for multiple breakpoints.
/// Coincident handles are permitted. A handle cannot cross its neighbors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeState<const N: usize = 2> {
    min: i64,
    max: i64,
    step: u64,
    values: [i64; N],
    active: usize,
}
impl<const N: usize> RangeState<N> {
    /// Sort and clamp the initial values, with one-unit steps.
    #[must_use]
    pub fn new(min: i64, max: i64, mut values: [i64; N]) -> Self {
        let (min, max) = (min.min(max), min.max(max));
        values.sort_unstable();
        for v in &mut values {
            *v = (*v).clamp(min, max);
        }
        Self {
            min,
            max,
            step: 1,
            values,
            active: 0,
        }
    }
    /// Snap handles to increments from the minimum. Both end points
    /// remain reachable. A zero step becomes one.
    #[must_use]
    pub fn step(mut self, step: u64) -> Self {
        self.step = step.max(1);
        for i in 0..N {
            self.values[i] = self.snap(i128::from(self.values[i]));
        }
        self
    }
    fn snap(&self, value: i128) -> i64 {
        let (min, max, step) = (
            i128::from(self.min),
            i128::from(self.max),
            i128::from(self.step),
        );
        if value >= max {
            return self.max;
        }
        if value <= min {
            return self.min;
        }
        (min + ((value - min + step / 2) / step) * step).min(max) as i64
    }
    /// Committed values from left to right.
    #[must_use]
    pub fn values(&self) -> &[i64; N] {
        &self.values
    }
    /// The active handle, if any.
    #[must_use]
    pub fn active(&self) -> Option<usize> {
        (N > 0).then_some(self.active)
    }
    /// Change the keyboard or drag target.
    pub fn select(&mut self, index: usize) -> bool {
        if index >= N {
            return false;
        }
        self.active = index;
        true
    }
    /// Move the selected handle to a value, respecting the step and neighbors.
    pub fn set(&mut self, value: i64) -> bool {
        let Some(i) = self.active() else { return false };
        let left = if i == 0 { self.min } else { self.values[i - 1] };
        let right = self.values.get(i + 1).copied().unwrap_or(self.max);
        let next = self.snap(i128::from(value)).clamp(left, right);
        if next == self.values[i] {
            return false;
        }
        self.values[i] = next;
        true
    }
    /// Move the active handle by a signed number of steps.
    pub fn move_by(&mut self, steps: i64) -> bool {
        let Some(i) = self.active() else { return false };
        let start = i128::from(self.values[i]);
        let step = i128::from(self.step);
        let excess = (start - i128::from(self.min)) % step;
        let adjustment = if steps < 0 && excess != 0 {
            step - excess
        } else {
            0
        };
        let next = start
            .saturating_add(step * i128::from(steps))
            .saturating_add(adjustment);
        self.set(next.clamp(i128::from(self.min), i128::from(self.max)) as i64)
    }
    /// Arrow keys step, Home and End move to the bounds, and Tab and
    /// BackTab switch handles. Returns false when focus should leave.
    pub fn key(&mut self, key: KeyCode) -> bool {
        use KeyCode::*;
        if N == 0 {
            return false;
        }
        match key {
            Left | Down => {
                self.move_by(-1);
            }
            Right | Up => {
                self.move_by(1);
            }
            Home => {
                self.set(self.min);
            }
            End => {
                self.set(self.max);
            }
            Tab => return self.select(self.active + 1),
            BackTab if self.active > 0 => return self.select(self.active - 1),
            _ => return false,
        }
        true
    }
    fn offset(&self, value: i64, width: u16) -> u16 {
        let range = i128::from(self.max) - i128::from(self.min);
        if range == 0 {
            return 0;
        }
        let distance = i128::from(value) - i128::from(self.min);
        ((distance * i128::from(width.saturating_sub(1)) + range / 2) / range) as u16
    }
    /// Map a screen coordinate to a snapped value, clamping a horizontal drag.
    #[must_use]
    pub fn value_at(&self, area: Rect, x: u16) -> i64 {
        let width = (area.right() - area.x).saturating_sub(1);
        if width == 0 {
            return self.min;
        }
        let x = x.saturating_sub(area.x).min(width);
        let span = i128::from(self.max) - i128::from(self.min);
        let value = (span * i128::from(x) + i128::from(width / 2)) / i128::from(width);
        self.snap(i128::from(self.min) + value)
    }
    /// Activate the nearest handle and move to the pointer. Equal distances
    /// prefer the active handle. Returns false for a miss.
    pub fn press(&mut self, area: Rect, pos: Position) -> bool {
        if N == 0 || !area.contains(pos) || pos.y != area.y {
            return false;
        }
        let width = area.right() - area.x;
        let target = pos.x - area.x;
        self.active = (0..N)
            .min_by_key(|&i| {
                (
                    self.offset(self.values[i], width).abs_diff(target),
                    i != self.active,
                )
            })
            .unwrap_or(0);
        self.set(self.value_at(area, pos.x));
        true
    }
}

/// Horizontal multi-handle range control. The span between outer handles is highlighted.
#[derive(Debug, Clone, Copy)]
pub struct RangeSlider<'a, const N: usize = 2> {
    state: &'a RangeState<N>,
    track: Style,
    fill: Style,
    active: Style,
}
impl<'a, const N: usize> RangeSlider<'a, N> {
    /// Borrow values and active handle from the caller.
    #[must_use]
    pub fn new(state: &'a RangeState<N>) -> Self {
        Self {
            state,
            track: Style::new().fg(Color::DarkGray),
            fill: Style::new().fg(Color::Cyan),
            active: Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
        }
    }
    /// Override track, selected region and active thumb colors.
    #[must_use]
    pub fn styles(mut self, track: Style, fill: Style, active: Style) -> Self {
        self.track = track;
        self.fill = fill;
        self.active = active;
        self
    }
}
impl<const N: usize> Widget for RangeSlider<'_, N> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() || N == 0 {
            return;
        }
        let width = area.right() - area.x;
        let position = |i| area.x + self.state.offset(self.state.values[i], width);
        let first = position(0);
        let last = position(N - 1);
        for x in area.x..area.right() {
            let (ch, style) = if (first..=last).contains(&x) {
                ('━', self.fill)
            } else {
                ('─', self.track)
            };
            buf.set_cell(Position::new(x, area.y), ch, style);
        }
        for i in 0..N {
            buf.set_cell(Position::new(position(i), area.y), '○', self.fill);
        }
        buf.set_cell(
            Position::new(position(self.state.active), area.y),
            '●',
            self.active,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coincident_thumbs_and_uneven_steps() {
        let mut s = RangeState::new(0, 10, [10, 0, 10]).step(3);
        assert!(s.key(KeyCode::End));
        assert_eq!(s.values(), &[10, 10, 10]);
        assert!(s.key(KeyCode::Left));
        assert_eq!(s.values(), &[9, 10, 10]);
        assert!(s.key(KeyCode::Tab));
        assert!(s.key(KeyCode::Home));
        assert_eq!(s.values(), &[9, 9, 10]);
        assert!(s.press(Rect::new(0, 0, 11, 1), Position::new(9, 0)));
        assert_eq!(s.active(), Some(1));
    }
    #[test]
    fn handles_extreme_and_degenerate_inputs() {
        let area = Rect::new(3, 4, 201, 1);
        let mut full = RangeState::new(i64::MIN, i64::MAX, [i64::MIN, i64::MAX]);
        assert_eq!(full.value_at(area, 0), i64::MIN);
        assert_eq!(full.value_at(area, 600), i64::MAX);
        assert!(full.press(area, Position::new(4, 4)));
        let mut one = RangeState::new(1, 1, [1, 1]).step(0);
        assert_eq!(one.value_at(area, 50), 1);
        assert!(!one.set(0));
        let mut empty = RangeState::new(0, 1, []);
        assert!(!empty.key(KeyCode::Tab));
        assert!(!empty.press(area, area.position()));
        RangeSlider::new(&empty).render(area, &mut Buffer::empty(area));
    }
}
