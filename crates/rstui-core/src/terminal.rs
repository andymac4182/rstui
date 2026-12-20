//! The frame driver that turns "describe a frame" into "update the screen".
//!
//! [`Terminal`] owns a [`Backend`] and a pair of [`Buffer`]s and runs the
//! render loop every TUI needs: size the surface, let the caller draw a frame,
//! send only the cells that changed, place the cursor, then swap buffers so the
//! next frame is drawn from a clean slate. It is the seam a Bubble Tea–style
//! `Model`/`Msg`/`Cmd` runtime will sit on top of — the runtime decides *what*
//! to draw, [`Terminal`] decides *how little* to send.
//!
//! Double buffering is what makes redraws cheap and flicker-free: the caller
//! always draws into a freshly blank [`Frame`], and the other buffer remembers
//! what is on screen so [`Buffer::diff`](crate::Buffer::diff) can report just
//! the delta. Cells the new frame leaves blank are diffed away too, so content
//! that disappears is cleared without the caller tracking it.
//!
//! Like the rest of `rstui-core` this is dependency-free and TTY-free: drive a
//! [`Terminal`] over a [`TestBackend`](crate::TestBackend) and assert on the
//! resulting screen with no terminal involved.
//!
//! Only a fullscreen viewport is supported in this slice. Inline and
//! fixed-size viewports are a later surface and are deliberately not stubbed.
//!
//! # Example
//!
//! ```
//! use rstui_core::{Position, Style, Terminal, TestBackend};
//!
//! let mut terminal = Terminal::new(TestBackend::new(12, 1)).unwrap();
//!
//! let completed = terminal
//!     .draw(|frame| {
//!         let area = frame.area();
//!         frame
//!             .buffer_mut()
//!             .set_str(area.position(), "hello rstui", Style::new());
//!         frame.set_cursor_position(Position::new(11, 0));
//!     })
//!     .unwrap();
//!
//! assert_eq!(completed.count, 0);
//! assert_eq!(format!("{}", terminal.backend()), "hello rstui \n");
//! assert!(terminal.backend().cursor_visible());
//! ```

use crate::backend::Backend;
use crate::buffer::Buffer;
use crate::geometry::{Position, Rect, Size};
use crate::widget::Widget;

/// A single in-progress frame handed to the render closure.
///
/// A `Frame` wraps the buffer the caller draws into plus the metadata a render
/// pass usually wants: the drawable [`area`](Frame::area), a monotonically
/// increasing [`count`](Frame::count) useful for animation phase, and an
/// optional cursor position the [`Terminal`] applies after flushing.
///
/// Rendering begins with a blank surface. An opaque layer drawn first can
/// restore just the changed tiles. No render pass sees stale cells.
#[derive(Debug)]
pub struct Frame<'a> {
    cursor_position: Option<Position>,
    area: Rect,
    count: usize,
    buffer: &'a mut Buffer,
    previous: Option<&'a mut Buffer>,
    reused: &'a mut Option<Rect>,
    pending_reset: &'a mut bool,
    full_row_scroll: bool,
}

impl Frame<'_> {
    pub(crate) fn paint_layer(
        buffer: &mut Buffer,
        render: impl FnOnce(&mut Frame<'_>),
    ) -> Option<Position> {
        let mut frame = Frame {
            cursor_position: None,
            area: buffer.area(),
            count: 0,
            buffer,
            previous: None,
            reused: &mut None,
            pending_reset: &mut false,
            full_row_scroll: false,
        };
        render(&mut frame);
        frame.cursor_position.filter(|p| frame.area.contains(*p))
    }

    /// The region available to draw into. A full-screen frame starts at the
    /// origin. A cached panel keeps its absolute screen coordinates.
    #[must_use]
    pub fn area(&self) -> Rect {
        self.area
    }

    /// The drawable area's size, a convenience over [`Frame::area`].
    #[must_use]
    pub fn size(&self) -> Size {
        self.area.size()
    }

    /// The number of frames drawn before this one (`0` for the first frame).
    ///
    /// Handy as a deterministic clock for animations and spinners without
    /// reaching for wall-clock time.
    #[must_use]
    pub fn count(&self) -> usize {
        self.count
    }

    /// The buffer this frame draws into.
    pub fn buffer_mut(&mut self) -> &mut Buffer {
        *self.reused = None;
        if std::mem::take(self.pending_reset) {
            self.buffer.reset();
        }
        self.buffer
    }

    pub(crate) fn layer_bounds(&self) -> Rect {
        self.buffer.area()
    }

    pub(crate) fn start_panel(&mut self, surface: &Buffer, panel: Rect, fill: crate::Cell) -> bool {
        if *self.pending_reset && self.buffer.start_panel(surface, panel, fill) {
            *self.pending_reset = false;
            *self.reused = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn copy_layer(
        &mut self,
        surface: &Buffer,
        clip: Rect,
        retired: Option<&crate::buffer::LayerSnapshot>,
    ) {
        if let (Some(retired), Some(previous)) = (retired, self.previous.as_deref_mut()) {
            previous.advance_layer(retired, surface);
            // The back buffer may still be on the retired version as
            // well. Record the changed tiles before the first layer
            // restores them. Scattered edits need no full screen copy.
            if *self.pending_reset {
                self.buffer.advance_layer(retired, surface);
            }
        }
        if surface.area() != clip {
            self.buffer_mut().copy_region(surface, clip);
        } else if std::mem::take(self.pending_reset) {
            *self.reused = None;
            self.buffer.start_layer(surface);
        } else {
            self.buffer_mut().copy_layer(surface);
        }
    }

    /// Whether the backend prefers long vertical copies to cover a full
    /// row. When using [`Self::copy_previous`] for a wide scrolling view,
    /// consider including its blank right margin if it moves identically.
    /// On backends that support scrolling individual panes a narrower
    /// copy can save work. The final image must be the same either way.
    #[must_use]
    pub fn prefers_full_row_scroll(&self) -> bool {
        self.full_row_scroll
    }

    /// Copy a rectangle from the previous frame to a new position. Use
    /// this when scrolling a list of immutable rows. Paint newly exposed
    /// rows normally. A translated rectangle still participates in the
    /// diff and can be corrected by later writes.
    ///
    /// Returns false without writing on a first frame, clear, resize,
    /// empty rectangle or out-of-bounds source or destination. Fall back
    /// to a normal draw in these cases.
    #[must_use]
    pub fn copy_previous(&mut self, source: Rect, dest: Position) -> bool {
        let Some(previous) = self.previous.as_deref_mut() else {
            return false;
        };
        let target = Rect::new(dest.x, dest.y, source.width, source.height);
        if source.is_empty()
            || self.buffer.area() != previous.area()
            || source.intersection(previous.area()) != source
            || target.intersection(self.buffer.area()) != target
        {
            return false;
        }
        *self.reused = None;
        if std::mem::take(self.pending_reset) {
            self.buffer.reset_for_copy(target);
        }
        self.buffer.copy_and_mark(previous, source, target);
        true
    }

    /// Restores a rectangle from the last presented frame. Returns false
    /// on the first draw, after a clear or resize, or if the rectangle
    /// does not fit. Draw the region normally on a miss.
    ///
    /// The caller decides when the visible content (including styling and
    /// overlays) is unchanged. Calling this last also skips diffing the
    /// rectangle. Later writes remain safe. For large regions the terminal
    /// can still skip untouched tiles when a small overlay is drawn on top.
    #[must_use]
    pub fn reuse_region(&mut self, area: Rect) -> bool {
        let Some(previous) = self.previous.as_deref_mut() else {
            return false;
        };
        if area.is_empty()
            || self.buffer.area() != previous.area()
            || area.intersection(previous.area()) != area
        {
            return false;
        }
        self.buffer
            .reuse_region(previous, area, std::mem::take(self.pending_reset));
        *self.reused = Some(area);
        true
    }

    /// Draws `widget` into `area` of this frame.
    ///
    /// The ergonomic entry point a view reaches for. It is exactly
    /// [`Widget::render`] against this frame's buffer — widgets compose by
    /// rendering sub-widgets into sub-areas carved out with
    /// [`Layout`](crate::Layout). Any `W: Widget` works: the concrete widget
    /// set lives in the `rstui-widgets` crate, and a custom widget plugs in
    /// here identically.
    pub fn render_widget<W: Widget>(&mut self, widget: W, area: Rect) {
        widget.render(area, self.buffer_mut());
    }

    /// Requests that the cursor be shown at `position` after this frame is
    /// flushed.
    ///
    /// If a frame never calls this the cursor is hidden, which is what most
    /// full-screen TUIs want; an input widget calls it to park the caret.
    pub fn set_cursor_position(&mut self, position: Position) {
        self.cursor_position = Some(position);
    }
}

/// A read-only view of the frame that was just rendered, returned by
/// [`Terminal::draw`].
///
/// It borrows the buffer that is now on screen so callers (and tests) can
/// inspect exactly what was presented, along with its area and frame number.
#[derive(Debug)]
pub struct CompletedFrame<'a> {
    /// The buffer that is now displayed.
    pub buffer: &'a Buffer,
    /// The area that buffer covered.
    pub area: Rect,
    /// The zero-based number of this frame.
    pub count: usize,
}

/// Drives the double-buffered render loop over a [`Backend`].
///
/// Construct one with [`Terminal::new`], then call [`Terminal::draw`] once per
/// frame. The terminal is generic over the backend and monomorphized over it
/// (the [`Backend`] trait is intentionally not object-safe), so there is no
/// dynamic dispatch on the hot path.
#[derive(Debug)]
pub struct Terminal<B: Backend> {
    backend: B,
    /// Front/back buffers. `current` is drawn into; the other tracks what is
    /// on screen so the diff is minimal.
    buffers: [Buffer; 2],
    current: usize,
    last_known_area: Rect,
    frame_count: usize,
    presented: bool,
    reused: Option<Rect>,
    pending_reset: bool,
}

impl<B: Backend> Terminal<B> {
    /// Creates a terminal sized to the backend's current surface.
    ///
    /// Both buffers start blank, so the first [`draw`](Terminal::draw) flushes
    /// every non-blank cell the frame produces.
    ///
    /// # Errors
    ///
    /// Returns [`B::Error`](Backend::Error) if the backend size cannot be
    /// queried.
    pub fn new(backend: B) -> Result<Self, B::Error> {
        let area = Rect::from_size(backend.size()?);
        Ok(Self {
            backend,
            buffers: [Buffer::frame(area), Buffer::frame(area)],
            current: 0,
            last_known_area: area,
            frame_count: 0,
            presented: false,
            reused: None,
            pending_reset: false,
        })
    }

    /// A shared reference to the underlying backend.
    #[must_use]
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// A mutable reference to the underlying backend.
    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Consumes the terminal and returns the backend, e.g. to restore terminal
    /// state on shutdown.
    #[must_use]
    pub fn into_backend(self) -> B {
        self.backend
    }

    /// The area the terminal currently believes the screen covers.
    #[must_use]
    pub fn area(&self) -> Rect {
        self.last_known_area
    }

    /// Builds the [`Frame`] for the next render pass.
    ///
    /// Most callers use [`Terminal::draw`]; this is exposed for runtimes that
    /// want to own the loop and call [`Terminal::flush`] themselves.
    pub fn get_frame(&mut self) -> Frame<'_> {
        let count = self.frame_count;
        let area = self.last_known_area;
        let [a, b] = &mut self.buffers;
        let (buffer, previous) = if self.current == 0 { (a, b) } else { (b, a) };
        Frame {
            cursor_position: None,
            area,
            count,
            buffer,
            previous: self.presented.then_some(previous),
            reused: &mut self.reused,
            pending_reset: &mut self.pending_reset,
            full_row_scroll: self.backend.prefers_full_row_scroll(),
        }
    }

    /// Renders one frame and presents it.
    ///
    /// The flow is: reconcile the surface size, hand `render` a blank
    /// [`Frame`], diff the result against what is on screen and send only the
    /// changed cells, apply the requested cursor state, flush the backend, and
    /// swap buffers so the next frame starts clean.
    ///
    /// Returns a [`CompletedFrame`] borrowing the buffer that is now displayed.
    ///
    /// # Errors
    ///
    /// Returns [`B::Error`](Backend::Error) if any backend operation fails.
    pub fn draw<F>(&mut self, render: F) -> Result<CompletedFrame<'_>, B::Error>
    where
        F: FnOnce(&mut Frame),
    {
        self.autoresize()?;

        let count = self.frame_count;
        let mut frame = self.get_frame();
        render(&mut frame);
        let cursor_position = frame.cursor_position;

        self.flush()?;

        match cursor_position {
            None => self.backend.hide_cursor()?,
            Some(position) => {
                self.backend.show_cursor()?;
                self.backend.set_cursor_position(position)?;
            }
        }

        self.backend.flush()?;
        self.swap_buffers();
        self.presented = true;
        self.reused = None;
        self.frame_count = self.frame_count.wrapping_add(1);

        let area = self.last_known_area;
        Ok(CompletedFrame {
            buffer: &self.buffers[1 - self.current],
            area,
            count,
        })
    }

    /// Sends the cells that changed since the last presented frame to the
    /// backend.
    ///
    /// Exposed so a runtime owning the loop can drive `get_frame` → `flush`
    /// itself; [`Terminal::draw`] calls this for you.
    ///
    /// # Errors
    ///
    /// Returns [`B::Error`](Backend::Error) if the backend draw fails.
    pub fn flush(&mut self) -> Result<(), B::Error> {
        // Empty and cursor-only frames still erase the previous content.
        if std::mem::take(&mut self.pending_reset) {
            self.buffers[self.current].reset();
        }
        // Borrow the two buffer slots and the backend as disjoint fields so
        // the diff (which borrows `buffers`) and the draw (which borrows
        // `backend`) can coexist without an intermediate allocation.
        let previous = &self.buffers[1 - self.current];
        let current = &self.buffers[self.current];
        let reused = self.reused.or_else(|| {
            current
                .reused_rows(previous)
                .and_then(|(old, new)| (old == new).then_some(new))
        });
        if let Some(area) = reused {
            self.backend.draw_partial(crate::backend::PartialDiff {
                previous,
                current,
                unchanged: area,
            })
        } else {
            self.backend.draw_diff(previous, current)
        }
    }

    /// Clears the screen and forces the next frame to redraw in full.
    ///
    /// The on-screen-tracking buffer is reset to blank so the following diff
    /// reports every non-blank cell, matching the now-empty terminal.
    ///
    /// # Errors
    ///
    /// Returns [`B::Error`](Backend::Error) if the backend clear fails.
    pub fn clear(&mut self) -> Result<(), B::Error> {
        self.presented = false;
        self.reused = None;
        self.backend.clear()?;
        self.buffers[1 - self.current].reset();
        Ok(())
    }

    /// Resizes both buffers to `area` and forces a full redraw.
    ///
    /// A terminal resize reflows whatever was on screen, so the old contents
    /// can no longer be trusted; this clears the surface and invalidates the
    /// tracking buffer so the next frame is sent in full.
    ///
    /// # Errors
    ///
    /// Returns [`B::Error`](Backend::Error) if clearing the resized surface
    /// fails.
    pub fn resize(&mut self, area: Rect) -> Result<(), B::Error> {
        // Preserve pending manual writes. A deferred reset is logically
        // empty, and the last presentation will be discarded by clear.
        let current = &mut self.buffers[self.current];
        if std::mem::take(&mut self.pending_reset) {
            current.reset_frame(area);
        } else {
            current.resize_frame(area);
        }
        self.buffers[1 - self.current].reset_frame(area);
        self.last_known_area = area;
        self.clear()
    }

    /// Resizes to match the backend if the surface size changed.
    fn autoresize(&mut self) -> Result<(), B::Error> {
        let area = Rect::from_size(self.backend.size()?);
        if area != self.last_known_area {
            self.resize(area)?;
        }
        Ok(())
    }

    // Keep an opaque layer until we know the first operation. A matching
    // cache hit or frame copy can often restore the surface in place.
    // Every other access, including an empty flush, resets it first.
    fn swap_buffers(&mut self) {
        self.current = 1 - self.current;
        let next = &mut self.buffers[self.current];
        self.pending_reset = next.has_layer();
        if !self.pending_reset {
            next.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::buffer::Cell;
    use crate::style::Style;
    use crate::{Color, TestBackend};
    use std::convert::Infallible;

    fn overlay(buf: &mut Buffer, i: u16) {
        let x = (113 * i) % buf.area().width;
        let y = (37 * i) % buf.area().height;
        buf.set_cell(Position::new(x, y), 'x', Style::new().fg(Color::Blue));
        buf.fill_region(Rect::new(x, y, 23, 2), Cell::new('x'));
        buf.set_cell(Position::new(i % 3, 0), '!', Style::new());
        if i % 17 == 16 {
            buf.fill_region(Rect::new(1, 1, 200, 60), Cell::new('w'));
        }
    }

    #[test]
    fn cached_first_layer_replays_only_exact_cells_and_erases_every_margin() {
        use crate::WidgetCache;
        let mut t = Terminal::new(TestBackend::new(203, 61)).unwrap();
        let screen = t.area();
        let cache = WidgetCache::new();
        for area in [
            screen,
            Rect::new(2, 3, 197, 56),
            Rect::new(5, 7, 176, 48),
            Rect::new(0, 4, 203, 54),
        ] {
            for i in 0..48 {
                let key = i / 13;
                let background = |buf: &mut Buffer| {
                    buf.fill_region(area, Cell::new(if key % 2 == 0 { '.' } else { '#' }));
                    for dy in 0..area.height {
                        buf.set_cell(
                            Position::new(area.x + dy, area.y + dy),
                            'z',
                            Style::new().fg(Color::Red),
                        );
                    }
                };
                let mut reference = Buffer::empty(screen);
                background(&mut reference);
                overlay(&mut reference, i);
                let drawn = t
                    .draw(|f| {
                        cache.render_frame(key, area, f, |layer| background(layer.buffer_mut()));
                        overlay(f.buffer_mut(), i);
                    })
                    .unwrap();
                assert_eq!(drawn.buffer, &reference);
                assert_eq!(t.backend().buffer(), &reference);
                if i == 6 {
                    assert!(t.pending_reset);
                }
            }
        }
    }

    #[test]
    fn writing_beside_a_copy_retains_the_origin_until_an_overlay_touches_it() {
        let mut term = Terminal::new(TestBackend::new(203, 61)).unwrap();
        let region = Rect::new(4, 3, 180, 55);
        term.draw(|f| f.buffer_mut().fill_region(region, Cell::new('F')))
            .unwrap();
        let mut f = term.get_frame();
        assert!(f.reuse_region(region));
        f.buffer_mut()
            .set_cell(Position::new(3, 6), '!', Style::new());
        let origin =
            |frame: &Frame<'_>| frame.buffer.reused_rows(frame.previous.as_deref().unwrap());
        assert_eq!(origin(&f), Some((region, region)));
        f.buffer_mut().row_slice_mut(3, 3..5).fill(Cell::EMPTY);
        assert_eq!(origin(&f), None);
        term.flush().unwrap();
        assert_eq!(term.backend().buffer(), &term.buffers[term.current]);
    }

    #[test]
    fn copied_first_layer_retains_the_last_overlay_only_inside_the_new_clip() {
        let mut t = Terminal::new(TestBackend::new(207, 66)).unwrap();
        let screen = t.area();
        t.draw(|f| f.buffer_mut().fill_region(screen, Cell::new('a')))
            .unwrap();
        for i in 0..100 {
            let x = i % 9;
            let y = i % 5;
            let clip = Rect::new(x, y, screen.width - x - i % 3, screen.height - y - i % 4);
            let mut reference = Buffer::empty(screen);
            reference.copy_region(t.backend().buffer(), clip);
            overlay(&mut reference, i);
            t.draw(|f| {
                assert!(f.reuse_region(clip));
                overlay(f.buffer_mut(), i);
            })
            .unwrap();
            assert_eq!(t.backend().buffer(), &reference);
        }
    }

    #[test]
    fn deferred_layers_never_leak_to_an_empty_frame_resize_clear_or_manual_access() {
        for case in 0..9 {
            let mut t = Terminal::new(TestBackend::new(193, 57)).unwrap();
            let area = t.area();
            t.draw(|f| f.buffer_mut().fill_region(area, Cell::new('#')))
                .unwrap();
            t.draw(|f| assert!(f.reuse_region(area))).unwrap();
            assert!(t.pending_reset);
            let blank = Buffer::empty(area);
            match case {
                0 => {
                    t.draw(|_| {}).unwrap();
                }
                1 => {
                    t.draw(|f| f.set_cursor_position(Position::new(2, 3)))
                        .unwrap();
                }
                2 => {
                    t.clear().unwrap();
                    t.draw(|f| assert!(!f.reuse_region(area))).unwrap();
                }
                3 => {
                    t.backend_mut().resize(110, 48);
                    t.draw(|_| {}).unwrap();
                }
                4 => {
                    t.resize(area).unwrap();
                    t.draw(|_| {}).unwrap();
                }
                5 => {
                    t.flush().unwrap();
                }
                6 => {
                    assert_eq!(t.get_frame().buffer_mut(), &blank);
                    t.flush().unwrap();
                }
                7 => {
                    let one = Rect::new(3, 4, 1, 1);
                    let mut expected = Buffer::empty(area);
                    expected.copy_region(t.backend().buffer(), one);
                    t.draw(|f| assert!(f.copy_previous(one, Position::new(3, 4))))
                        .unwrap();
                    assert_eq!(t.backend().buffer(), &expected);
                    continue;
                }
                _ => {
                    assert!(!t.get_frame().reuse_region(Rect::new(194, 1, 1, 1)));
                    t.flush().unwrap();
                }
            }
            assert_eq!(
                t.backend().buffer(),
                &Buffer::empty(t.area()),
                "case {case}"
            );
        }
    }

    #[test]
    fn reuse_preserves_the_region_and_clears_everything_else() {
        let mut term = Terminal::new(TestBackend::new(7, 4)).unwrap();
        let region = Rect::new(1, 1, 4, 2);
        term.draw(|f| {
            assert!(!f.reuse_region(region));
            for y in 0..4 {
                f.buffer_mut().set_str(
                    Position::new(0, y),
                    "你好abcd!",
                    Style::new().fg(Color::Red),
                );
            }
        })
        .unwrap();
        term.draw(|f| {
            assert!(!f.reuse_region(Rect::new(6, 1, 4, 3)));
            assert!(f.reuse_region(region));
        })
        .unwrap();
        assert_eq!(
            term.backend().to_string(),
            "       \n 好abc  \n 好abc  \n       \n"
        );
        term.draw(|f| {
            assert!(f.reuse_region(region));
            f.render_widget("x", region);
            f.buffer_mut()
                .set_cell(Position::new(2, 2), 'y', Style::new());
        })
        .unwrap();
        assert_eq!(
            term.backend().to_string(),
            "       \n xabc  \n 好ybc  \n       \n"
        );
        term.clear().unwrap();
        term.draw(|f| assert!(!f.reuse_region(region))).unwrap();
        term.backend_mut().resize(10, 10);
        term.draw(|f| assert!(!f.reuse_region(region))).unwrap();
    }

    #[test]
    fn large_first_copies_clear_the_rest_of_the_back_buffer() {
        let mut term = Terminal::new(TestBackend::new(80, 36)).unwrap();
        let area = term.area();
        for c in ['a', 'b'] {
            term.draw(|f| f.buffer_mut().fill_region(area, Cell::new(c)))
                .unwrap();
        }
        let mut expected = term.backend().buffer().clone();
        // Move in both axes and cover an edge or the whole buffer.
        for (i, (source, dest)) in [
            (Rect::new(0, 0, 70, 28), Position::new(4, 4)),
            (Rect::new(4, 4, 70, 28), Position::new(2, 2)),
            (Rect::new(0, 2, 80, 34), Position::ORIGIN),
            (area, Position::ORIGIN),
            (Rect::new(3, 2, 69, 28), Position::new(3, 2)),
        ]
        .into_iter()
        .enumerate()
        {
            let mut next = Buffer::empty(area);
            next.blit(&expected, source, dest);
            let p = Position::new(23, 9);
            let c = Cell::new(char::from(b'X' + i as u8));
            *next.get_mut(p).unwrap() = c;
            let completed = term
                .draw(|f| {
                    assert!(f.copy_previous(source, dest));
                    *f.buffer_mut().get_mut(p).unwrap() = c;
                })
                .unwrap();
            assert_eq!(completed.buffer, &next);
            assert_eq!(term.backend().buffer(), &next);
            expected = next;
        }
        term.draw(|_| {}).unwrap();
        assert_eq!(term.backend().buffer(), &Buffer::empty(area));
    }

    #[test]
    fn pinned_and_translated_rectangles_leave_the_remaining_cells_in_sync() {
        for (x, pinned) in [
            (3, Rect::new(0, 0, 3, 6)),
            (2, Rect::new(6, 1, 2, 4)),
            (5, Rect::new(1, 3, 2, 3)),
            (2, Rect::new(4, 3, 2, 2)), // overlapping reuse invalidates the move
        ] {
            let mut term = Terminal::new(TestBackend::new(9, 6)).unwrap();
            term.draw(|f| {
                for pos in f.area().positions() {
                    f.buffer_mut().set_cell(
                        pos,
                        char::from(b'A' + (pos.y * 9 + pos.x) as u8),
                        Style::new().bg(crate::Color::Red),
                    );
                }
            })
            .unwrap();
            let before = term.backend().buffer().clone();
            let src = Rect::new(x, 2, 3, 4);
            let dest = Position::new(x, 1);
            let mut expected = Buffer::filled(before.area(), Cell::new('.'));
            expected.blit(&before, src, dest);
            expected.blit(&before, pinned, pinned.position());
            term.draw(|f| {
                let area = f.area();
                f.buffer_mut().fill_region(area, Cell::new('.'));
                assert!(f.copy_previous(src, dest));
                assert!(f.reuse_region(pinned));
            })
            .unwrap();
            assert_eq!(term.backend().buffer(), &expected);
        }
    }

    #[test]
    fn translated_rows_copy_from_the_last_presentation_and_are_diffed() {
        let mut term = Terminal::new(TestBackend::new(6, 4)).unwrap();
        let src = Rect::new(1, 1, 3, 2);
        let dest = Position::new(2, 0);
        term.draw(|f| {
            assert!(!f.copy_previous(src, dest));
            f.buffer_mut().set_str(
                Position::new(1, 1),
                "abc",
                Style::new().fg(crate::Color::Red),
            );
            f.buffer_mut()
                .set_str(Position::new(1, 2), "def", Style::new());
        })
        .unwrap();
        term.draw(|f| {
            assert!(f.reuse_region(f.area()));
            assert!(!f.copy_previous(src, Position::new(5, 0)));
            assert!(!f.copy_previous(Rect::new(5, 0, 3, 2), dest));
            assert!(!f.copy_previous(Rect::new(0, 0, 0, 1), dest));
            assert!(f.copy_previous(src, dest));
        })
        .unwrap();
        assert_eq!(
            term.backend().to_string(),
            "  abc \n adef \n def  \n      \n"
        );
        assert_eq!(term.backend().buffer().cells()[2].fg, crate::Color::Red);
        term.clear().unwrap();
        term.draw(|f| assert!(!f.copy_previous(src, dest))).unwrap();
        term.backend_mut().resize(10, 6);
        term.draw(|f| assert!(!f.copy_previous(src, dest))).unwrap();
    }

    #[test]
    fn new_sizes_buffers_to_the_backend() {
        let mut terminal = Terminal::new(TestBackend::new(10, 4)).unwrap();
        assert_eq!(terminal.area(), Rect::new(0, 0, 10, 4));
        // The frame the render closure receives covers the same area.
        assert_eq!(terminal.get_frame().area(), Rect::new(0, 0, 10, 4));
    }

    #[test]
    fn draw_presents_the_rendered_frame() {
        let mut terminal = Terminal::new(TestBackend::new(6, 1)).unwrap();
        let completed = terminal
            .draw(|frame| {
                let pos = frame.area().position();
                frame.buffer_mut().set_str(pos, "hi", Style::new());
            })
            .unwrap();

        assert_eq!(completed.count, 0);
        assert_eq!(completed.area, Rect::new(0, 0, 6, 1));
        assert_eq!(completed.buffer.get(Position::ORIGIN).unwrap().symbol, 'h');
        assert_eq!(format!("{}", terminal.backend()), "hi    \n");
    }

    #[test]
    fn vacated_cells_are_cleared_between_frames() {
        let mut terminal = Terminal::new(TestBackend::new(6, 1)).unwrap();
        terminal
            .draw(|f| {
                f.buffer_mut()
                    .set_str(Position::ORIGIN, "hello", Style::new());
            })
            .unwrap();
        assert_eq!(format!("{}", terminal.backend()), "hello \n");

        // The shorter second frame draws into a blank buffer, so "llo" must be
        // diffed away without the caller tracking it.
        terminal
            .draw(|f| {
                f.buffer_mut().set_str(Position::ORIGIN, "hi", Style::new());
            })
            .unwrap();
        assert_eq!(format!("{}", terminal.backend()), "hi    \n");
    }

    #[test]
    fn frame_count_increments_and_is_visible_during_render() {
        let mut terminal = Terminal::new(TestBackend::new(3, 1)).unwrap();
        let seen = std::cell::Cell::new(usize::MAX);
        let first = terminal.draw(|f| seen.set(f.count())).unwrap();
        assert_eq!(seen.get(), 0);
        assert_eq!(first.count, 0);

        let second = terminal.draw(|f| seen.set(f.count())).unwrap();
        assert_eq!(seen.get(), 1);
        assert_eq!(second.count, 1);
    }

    #[test]
    fn cursor_is_hidden_unless_a_frame_requests_it() {
        let mut terminal = Terminal::new(TestBackend::new(4, 1)).unwrap();

        terminal
            .draw(|f| f.set_cursor_position(Position::new(2, 0)))
            .unwrap();
        assert!(terminal.backend().cursor_visible());
        assert_eq!(
            terminal.backend_mut().cursor_position().unwrap(),
            Position::new(2, 0)
        );

        terminal.draw(|_| {}).unwrap();
        assert!(!terminal.backend().cursor_visible());
    }

    #[test]
    fn render_widget_draws_into_the_frame_buffer() {
        // Drives the `Widget` seam with the core `&str` blanket impl (concrete
        // widgets now live in `rstui-widgets`); the point is that whatever
        // `render_widget` is handed lands in this frame's buffer.
        let mut terminal = Terminal::new(TestBackend::new(4, 3)).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                frame.render_widget("hi", area);
            })
            .unwrap();

        assert_eq!(format!("{}", terminal.backend()), "hi  \n    \n    \n");
    }

    #[test]
    fn autoresize_redraws_the_full_screen_after_a_resize() {
        let mut terminal = Terminal::new(TestBackend::new(3, 1)).unwrap();
        terminal
            .draw(|f| {
                f.buffer_mut().set_str(Position::ORIGIN, "ab", Style::new());
            })
            .unwrap();

        terminal.backend_mut().resize(5, 2);
        let completed = terminal
            .draw(|f| {
                f.buffer_mut()
                    .set_str(Position::ORIGIN, "wxyz", Style::new());
            })
            .unwrap();

        assert_eq!(completed.area, Rect::new(0, 0, 5, 2));
        assert_eq!(terminal.area(), Rect::new(0, 0, 5, 2));
        assert_eq!(format!("{}", terminal.backend()), "wxyz \n     \n");
    }

    /// A backend that records how many cells each `draw` call received, so the
    /// diff-minimal contract can be asserted directly.
    #[derive(Debug)]
    struct RecordingBackend {
        inner: TestBackend,
        last_draw_len: usize,
    }

    impl RecordingBackend {
        fn new(width: u16, height: u16) -> Self {
            Self {
                inner: TestBackend::new(width, height),
                last_draw_len: 0,
            }
        }
    }

    #[test]
    fn frame_forwards_the_backends_scroll_preference() {
        let mut plain = Terminal::new(TestBackend::new(8, 3)).unwrap();
        plain
            .draw(|f| assert!(!f.prefers_full_row_scroll()))
            .unwrap();
        let mut rows = Terminal::new(RecordingBackend::new(8, 3)).unwrap();
        rows.draw(|f| assert!(f.prefers_full_row_scroll())).unwrap();
    }

    impl Backend for RecordingBackend {
        fn prefers_full_row_scroll(&self) -> bool {
            true
        }
        type Error = Infallible;

        fn draw<'a, I>(&mut self, cells: I) -> Result<(), Self::Error>
        where
            I: IntoIterator<Item = (Position, &'a Cell)>,
        {
            let cells: Vec<_> = cells.into_iter().collect();
            self.last_draw_len = cells.len();
            self.inner.draw(cells)
        }

        fn hide_cursor(&mut self) -> Result<(), Self::Error> {
            self.inner.hide_cursor()
        }

        fn show_cursor(&mut self) -> Result<(), Self::Error> {
            self.inner.show_cursor()
        }

        fn cursor_position(&mut self) -> Result<Position, Self::Error> {
            self.inner.cursor_position()
        }

        fn set_cursor_position(&mut self, position: Position) -> Result<(), Self::Error> {
            self.inner.set_cursor_position(position)
        }

        fn clear(&mut self) -> Result<(), Self::Error> {
            self.inner.clear()
        }

        fn size(&self) -> Result<Size, Self::Error> {
            self.inner.size()
        }

        fn flush(&mut self) -> Result<(), Self::Error> {
            self.inner.flush()
        }
    }

    #[test]
    fn redrawing_an_identical_frame_sends_zero_cells() {
        let mut terminal = Terminal::new(RecordingBackend::new(4, 1)).unwrap();
        let paint = |f: &mut Frame| {
            f.buffer_mut()
                .set_str(Position::ORIGIN, "ok", Style::new().fg(Color::Green));
        };

        terminal.draw(paint).unwrap();
        assert_eq!(terminal.backend().last_draw_len, 2);

        // Same content, drawn into a clean buffer: the diff is empty, so the
        // backend must receive nothing.
        terminal.draw(paint).unwrap();
        assert_eq!(terminal.backend().last_draw_len, 0);
    }
}
