//! Caller-owned raster for expensive, opaque widgets.

use crate::{Buffer, Frame, Position, Rect, Widget};
use std::cell::RefCell;

/// One prepared, opaque widget. Build and draw only when the key or area
/// changes. A cache hit copies the cells without rebuilding the widget.
///
/// Include every visual input (content revision, theme, scroll, etc.) in
/// the key. Use an inexpensive value key that doesn't allocate. The widget
/// renders onto an empty grid clipped to its own area, so include any
/// required background and leave popups or transparent overlays outside.
///
/// ```
/// use rstui_core::{Buffer, Rect, WidgetCache};
/// let cache = WidgetCache::new();
/// let mut screen = Buffer::empty(Rect::new(0, 0, 20, 2));
/// let revision = 1;
/// cache.render(revision, screen.area(), &mut screen, || "expensive panel");
/// screen.reset();
/// cache.render(revision, screen.area(), &mut screen, || -> &str { unreachable!() });
/// assert_eq!(screen.cells()[0].symbol, 'e');
/// ```
#[derive(Debug)]
pub struct WidgetCache<K> {
    entry: RefCell<Option<Entry<K>>>,
}

#[derive(Debug)]
struct Entry<K> {
    key: K,
    area: Rect,
    surface: Buffer,
    cursor: Option<Position>,
}

impl<K> Default for WidgetCache<K> {
    fn default() -> Self {
        Self {
            entry: RefCell::new(None),
        }
    }
}

impl<K: Eq> WidgetCache<K> {
    /// An empty cache. Storage is allocated lazily on the first draw.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Releases the stored key and cell grid.
    pub fn clear(&self) {
        self.entry.take();
    }

    /// Paints the prepared cells. The full area, including its origin,
    /// and the destination clip participate in invalidation.
    pub fn render<W: Widget>(
        &self,
        key: K,
        area: Rect,
        buf: &mut Buffer,
        build: impl FnOnce() -> W,
    ) {
        self.paint(
            key,
            area,
            buf.area(),
            |surface, clip| {
                if surface.area() == clip {
                    buf.copy_layer(surface);
                } else {
                    buf.copy_region(surface, clip);
                }
            },
            |surface| {
                build().render(area, surface);
                None
            },
        );
    }

    /// Cache an opaque group of widgets drawn with the usual frame API.
    /// The isolated frame covers only the clipped panel, uses absolute
    /// positions, starts blank and has no previous frame. Its count is zero.
    /// A cursor inside it is replayed on hits. Draw floating layers afterward.
    ///
    /// Include all inputs in the key, or [`clear`](Self::clear) on changes.
    /// This is useful for static panels alongside live updates. The closure
    /// runs on a miss only. Do not drive timers or update app state in it.
    ///
    /// ```
    /// use rstui_core::{Rect, Terminal, TestBackend, WidgetCache};
    /// let cache = WidgetCache::new();
    /// let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    /// let panel = Rect::new(4, 2, 32, 8);
    /// let revision = 1;
    /// terminal.draw(|frame| {
    ///     cache.render_frame(revision, panel, frame, |layer| {
    ///         layer.render_widget("Pinned rooms", layer.area());
    ///     });
    /// }).unwrap();
    /// ```
    pub fn render_frame(
        &self,
        key: K,
        area: Rect,
        frame: &mut Frame<'_>,
        render: impl FnOnce(&mut Frame<'_>),
    ) {
        let cursor = self.paint(
            key,
            area,
            frame.layer_bounds(),
            |surface, clip| frame.copy_layer(surface, clip),
            |surface| Frame::paint_layer(surface, render),
        );
        if let Some(position) = cursor {
            frame.set_cursor_position(position);
        }
    }

    fn paint(
        &self,
        key: K,
        area: Rect,
        bounds: Rect,
        paste: impl FnOnce(&Buffer, Rect),
        draw: impl FnOnce(&mut Buffer) -> Option<Position>,
    ) -> Option<Position> {
        let clip = area.intersection(bounds);
        if clip.is_empty() {
            return None;
        }
        if let Some(stored) = &*self.entry.borrow() {
            if stored.key == key && stored.area == area && stored.surface.area() == clip {
                paste(&stored.surface, clip);
                return stored.cursor;
            }
        }
        // No RefCell borrow across rendering. Keep storage on a key change
        // or resize whenever the backing capacity is sufficient.
        let mut surface = if let Some(mut old) = self.entry.take() {
            if old.surface.area() == clip {
                old.surface.reset();
            } else {
                old.surface.reset_area(clip);
            }
            old.surface
        } else {
            Buffer::empty(clip)
        };
        let cursor = draw(&mut surface);
        if surface.area() != clip {
            // A custom widget can replace its buffer. Never copy outside
            // the promised area or tag an incomplete layer as reusable.
            paste(&surface, clip);
            return cursor;
        }
        surface.finish_layer();
        paste(&surface, clip);
        self.entry.replace(Some(Entry {
            key,
            area,
            surface,
            cursor,
        }));
        cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cell, Position};

    #[test]
    fn frame_cache_replays_cursor_and_invalidates_overlapping_writes() {
        use crate::{Backend, Style, Terminal, TestBackend};
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let panel = Rect::new(3, 4, 50, 16);
        let pos = Position::new(6, 4);
        let cache = WidgetCache::new();
        let first = term
            .draw(|frame| {
                cache.render_frame(1, panel, frame, |layer| {
                    assert_eq!(layer.area(), panel);
                    assert!(!layer.reuse_region(panel));
                    layer.render_widget("edit", panel);
                    layer.set_cursor_position(pos);
                });
            })
            .unwrap()
            .buffer
            .clone();
        let next = term
            .draw(|frame| {
                cache.render_frame(1, panel, frame, |_| panic!("expected a cache hit"));
                frame.render_widget("unrelated", Rect::new(0, 0, 20, 1));
            })
            .unwrap()
            .buffer;
        assert_eq!(next.reused_rows(&first), Some((panel, panel)));
        assert!(term.backend().cursor_visible());
        assert_eq!(term.backend_mut().cursor_position().unwrap(), pos);
        term.draw(|frame| {
            cache.render_frame(1, panel, frame, |_| panic!("expected a cache hit"));
            frame.buffer_mut().set_cell(pos, '!', Style::new());
        })
        .unwrap();
        assert_eq!(term.backend().buffer().get(pos).unwrap().symbol, '!');
        term.draw(|frame| {
            cache.render_frame(1, panel, frame, |_| panic!("expected a cache hit"));
        })
        .unwrap();
        assert_eq!(term.backend().buffer().get(pos).unwrap().symbol, 't');
        let fresh = term
            .draw(|frame| {
                cache.render_frame(2, panel, frame, |layer| {
                    layer.render_widget("new", panel);
                    layer.set_cursor_position(Position::ORIGIN);
                });
            })
            .unwrap()
            .buffer;
        assert!(fresh.reused_rows(&first).is_none());
        assert_eq!(fresh.get(pos).unwrap().symbol, ' ');
        assert!(!term.backend().cursor_visible());
    }

    #[test]
    fn opaque_replay_handles_origins_clips_keys_and_shrinking_text() {
        let cache = WidgetCache::new();
        let mut buf = Buffer::filled(Rect::new(4, 3, 9, 4), Cell::new('.'));
        let panel = Rect::new(6, 4, 4, 2);
        cache.render(1, panel, &mut buf, || "test");
        buf.reset();
        cache.render(1, panel, &mut buf, || -> &str { panic!("cache miss") });
        assert_eq!(buf.get(Position::new(9, 4)).unwrap().symbol, 't');
        cache.render(2, panel, &mut buf, || "X");
        assert_eq!(buf.get(Position::new(9, 4)).unwrap().symbol, ' ');
        cache.render(2, Rect::new(11, 4, 4, 2), &mut buf, || "wide");
        assert_eq!(buf.get(Position::new(12, 4)).unwrap().symbol, 'i');
        cache.render(2, Rect::new(6, 4, 1, 1), &mut buf, || "Y");
        assert_eq!(buf.get(Position::new(6, 4)).unwrap().symbol, 'Y');
        cache.clear();
        cache.render(2, Rect::new(6, 4, 1, 1), &mut buf, || "Z");
        assert_eq!(buf.get(Position::new(6, 4)).unwrap().symbol, 'Z');
    }
}
