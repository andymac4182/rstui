//! Caller-owned raster for expensive, opaque widgets.

use crate::{Buffer, Rect, Widget};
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
    entry: RefCell<Option<(K, Rect, Buffer)>>,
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
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        if let Some((stored, outer, surface)) = &*self.entry.borrow() {
            if *stored == key && *outer == area && surface.area() == clip {
                buf.copy_region(surface, clip);
                return;
            }
        }
        // No RefCell borrow across user code. A changed key at the same
        // geometry reuses the existing cell allocation.
        let mut surface = match self.entry.take() {
            Some((_, _, mut grid)) if grid.area() == clip => {
                grid.reset();
                grid
            }
            _ => Buffer::empty(clip),
        };
        build().render(area, &mut surface);
        buf.copy_region(&surface, clip);
        self.entry.replace(Some((key, area, surface)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cell, Position};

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
