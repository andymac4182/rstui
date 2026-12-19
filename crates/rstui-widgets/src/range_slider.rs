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

/// What happens when a handle reaches a neighbour.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Crossing {
    /// Stop at the neighbouring value. Coincident handles are allowed.
    #[default]
    Clamp,
    /// Change order, following the moved handle as it crosses its neighbours.
    Swap,
    /// Move every crossed neighbour along with the active handle.
    Push,
}
/// Optional caption beneath a marked value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeTick<'a> {
    /// Value to mark. Ticks outside the scale are ignored.
    pub value: i64,
    /// Caption, clipped at the edge. Earlier ticks win overlapping labels.
    pub label: &'a str,
}
impl<'a> RangeTick<'a> {
    /// Mark a value on the track.
    #[must_use]
    pub fn new(value: i64, label: &'a str) -> Self {
        Self { value, label }
    }
}

/// Ordered thumbs with inclusive integer bounds. Use two handles for a
/// min/max filter, or a larger fixed array for multiple breakpoints.
/// Coincident handles are permitted. Handles stop at their neighbours by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeState<const N: usize = 2> {
    min: i64,
    max: i64,
    step: u64,
    values: [i64; N],
    active: usize,
    crossing: Crossing,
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
            crossing: Crossing::Clamp,
        }
    }
    /// Choose how moving a handle affects its neighbours.
    #[must_use]
    pub fn crossing(mut self, policy: Crossing) -> Self {
        self.crossing = policy;
        self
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
        let mut next = self.snap(i128::from(value));
        if self.crossing == Crossing::Clamp {
            let left = if i == 0 { self.min } else { self.values[i - 1] };
            let right = self.values.get(i + 1).copied().unwrap_or(self.max);
            next = next.clamp(left, right);
        }
        if next == self.values[i] {
            return false;
        }
        self.values[i] = next;
        match self.crossing {
            Crossing::Clamp => {}
            Crossing::Swap => {
                while self.active > 0 && self.values[self.active - 1] > next {
                    self.values.swap(self.active, self.active - 1);
                    self.active -= 1;
                }
                while self.active + 1 < N && self.values[self.active + 1] < next {
                    self.values.swap(self.active, self.active + 1);
                    self.active += 1;
                }
            }
            Crossing::Push => {
                for v in self.values[..i].iter_mut().rev().take_while(|v| **v > next) {
                    *v = next;
                }
                for v in self.values[i + 1..].iter_mut().take_while(|v| **v < next) {
                    *v = next;
                }
            }
        }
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
    ticks: &'a [RangeTick<'a>],
    tick_style: Style,
    segments: &'a [Style],
}
impl<'a, const N: usize> RangeSlider<'a, N> {
    /// Borrow values and active handle from the caller.
    #[must_use]
    pub fn new(state: &'a RangeState<N>) -> Self {
        Self {
            state,
            ticks: &[],
            tick_style: Style::new(),
            segments: &[],
            track: Style::new().fg(Color::DarkGray),
            fill: Style::new().fg(Color::Cyan),
            active: Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
        }
    }
    /// Mark values on the track and caption them on a second row if
    /// available. Supply ticks in ascending order. Handles cover marks.
    #[must_use]
    pub fn ticks(mut self, ticks: &'a [RangeTick<'a>], style: Style) -> Self {
        self.ticks = ticks;
        self.tick_style = style;
        self
    }
    /// Style the spans between consecutive handles, starting at the left.
    /// Missing styles use the fill color.
    #[must_use]
    pub fn segments(mut self, styles: &'a [Style]) -> Self {
        self.segments = styles;
        self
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
        if area.intersection(buf.area()).is_empty() || N == 0 {
            return;
        }
        let width = area.right() - area.x;
        let position = |i| area.x + self.state.offset(self.state.values[i], width);
        let first = position(0);
        let last = position(N - 1);
        buf.paint_region(
            Rect::new(area.x, area.y, first - area.x, 1),
            '─',
            self.track,
        );
        let mut left = first;
        for i in 1..N {
            let right = position(i);
            let style = self
                .segments
                .get(i - 1)
                .map_or(self.fill, |s| self.fill.patch(*s));
            buf.paint_region(Rect::new(left, area.y, right - left, 1), '━', style);
            left = right;
        }
        buf.paint_region(
            Rect::new(last + 1, area.y, area.right() - last - 1, 1),
            '─',
            self.track,
        );
        let mut after = area.x;
        for tick in self.ticks {
            if !(self.state.min..=self.state.max).contains(&tick.value) {
                continue;
            }
            let x = area.x + self.state.offset(tick.value, width);
            buf.set_cell(Position::new(x, area.y), '┬', self.tick_style);
            if area.bottom() - area.y < 2 || tick.label.is_empty() {
                continue;
            }
            let size = tick.label.chars().take(usize::from(width)).count() as u16;
            let start = x
                .saturating_sub(size / 2)
                .clamp(area.x, area.right() - size);
            if start < after {
                continue;
            }
            let line = Rect::new(start, area.y + 1, size, 1).intersection(buf.area());
            if !line.is_empty() {
                let cells = buf.row_slice_mut(line.y, line.x..line.right());
                for (cell, ch) in cells
                    .iter_mut()
                    .zip(tick.label.chars().skip(usize::from(line.x - start)))
                {
                    cell.symbol = if ch.is_control() { ' ' } else { ch };
                    cell.apply_style(self.tick_style);
                }
            }
            after = start.saturating_add(size).saturating_add(1);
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
    fn crossing_tracks_the_moved_thumb_or_pushes_its_neighbours() {
        let mut swap = RangeState::new(0, 100, [10, 20, 30]).crossing(Crossing::Swap);
        assert!(swap.set(45));
        assert_eq!(swap.values(), &[20, 30, 45]);
        assert_eq!(swap.active(), Some(2));
        assert!(swap.set(5));
        assert_eq!(swap.values(), &[5, 20, 30]);
        assert_eq!(swap.active(), Some(0));
        let mut push = swap.crossing(Crossing::Push);
        assert!(push.set(25));
        assert_eq!(push.values(), &[25, 25, 30]);
        push.select(2);
        push.set(0);
        assert_eq!(push.values(), &[0, 0, 0]);
    }

    #[test]
    fn labelled_segments_clip_and_keep_handles_on_top() {
        let s = RangeState::new(0, 10, [0, 4, 10]);
        let ticks = [
            RangeTick::new(0, "min"),
            RangeTick::new(1, "close"),
            RangeTick::new(5, "5"),
            RangeTick::new(10, "max"),
        ];
        let colors = [Style::new().fg(Color::Green), Style::new().fg(Color::Red)];
        let widget = RangeSlider::new(&s)
            .ticks(&ticks, Style::new())
            .segments(&colors);
        let area = Rect::new(3, 4, 11, 2);
        let mut buf = Buffer::empty(area);
        widget.render(area, &mut buf);
        let line = |y| {
            buf.row_slice(y, 3..14)
                .iter()
                .map(|c| c.symbol)
                .collect::<String>()
        };
        assert_eq!(line(4), "●┬━━○┬━━━━○");
        assert_eq!(line(5), "min  5  max");
        assert_eq!(buf.get(Position::new(5, 4)).unwrap().fg, Color::Green);
        assert_eq!(buf.get(Position::new(12, 4)).unwrap().fg, Color::Red);
        let mut clip = Buffer::empty(Rect::new(4, 5, 2, 1));
        widget.render(area, &mut clip);
        assert_eq!(clip.cells()[0].symbol, 'i');
        widget.render(Rect::new(u16::MAX, 0, 20, 2), &mut clip);
    }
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
