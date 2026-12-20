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
            false,
            |surface, clip, _| {
                if surface.area() == clip {
                    buf.copy_layer(surface);
                } else {
                    buf.copy_region(surface, clip);
                }
            },
            |surface, _| {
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
            false,
            |surface, clip, retired| frame.copy_layer(surface, clip, retired),
            |surface, _| Frame::paint_layer(surface, render),
        );
        if let Some(position) = cursor {
            frame.set_cursor_position(position);
        }
    }

    /// Paint a cached layer and cover part of it with an opaque panel.
    ///
    /// Equivalent to [`Self::render_frame`] followed by
    /// [`Buffer::fill_region`] on the frame. The layer's key need not
    /// include the panel position, size or fill. The panel is clipped to
    /// the frame independently of the layer, even for an empty layer.
    /// Its fill replaces all attributes. Draw the panel's contents after
    /// this call and override the cached cursor if the panel owns focus.
    ///
    /// For a moving drawer, call this first in the frame with a full-width
    /// layer. When possible, only the exposed background, newly covered
    /// cells and earlier overlays need repainting.
    ///
    /// ```
    /// use rstui_core::{Cell, Rect, Terminal, TestBackend, WidgetCache};
    /// let cache = WidgetCache::new();
    /// let mut term = Terminal::new(TestBackend::new(160, 60)).unwrap();
    /// for x in (60..80).rev() {
    ///     term.draw(|frame| {
    ///         let drawer = Rect::new(x, 0, 160 - x, 60);
    ///         cache.render_with_panel(1, frame.area(), frame, drawer, Cell::EMPTY, |layer| {
    ///             layer.render_widget("Overview", layer.area());
    ///         });
    ///         frame.render_widget("Details", drawer);
    ///     }).unwrap();
    /// }
    /// ```
    pub fn render_with_panel(
        &self,
        key: K,
        area: Rect,
        frame: &mut Frame<'_>,
        panel: Rect,
        fill: crate::Cell,
        render: impl FnOnce(&mut Frame<'_>),
    ) {
        let mut filled = false;
        let cursor = self.paint(
            key,
            area,
            frame.layer_bounds(),
            false,
            |surface, clip, retired| {
                if retired.is_none()
                    && surface.area() == clip
                    && frame.start_panel(surface, panel, fill)
                {
                    filled = true;
                } else {
                    frame.copy_layer(surface, clip, retired);
                }
            },
            |surface, _| Frame::paint_layer(surface, render),
        );
        if !filled {
            frame.buffer_mut().fill_region(panel, fill);
        }
        if let Some(position) = cursor {
            frame.set_cursor_position(position);
        }
    }

    /// Reuse the previous panel's pixels on a key change. As with
    /// [`Self::render_frame`], an exact hit skips the closure.
    ///
    /// The closure receives `None` and an empty panel on first use, after
    /// a clear, or when the requested rectangle or its clip changes.
    /// Otherwise it receives the old key and a frame containing **all**
    /// old cells. Replace every affected cell, including any trailing
    /// blanks and old styling. A panel cursor must be set again on each
    /// update. Floating overlays and the terminal cursor are separate
    /// from the stored cells.
    ///
    /// For unrelated keys, such as a theme change, call
    /// `panel.buffer_mut().reset()` and redraw everything. A single
    /// change can include several edits between frames. Account for
    /// the complete difference from the supplied key.
    ///
    /// ```
    /// use rstui_core::{Cell, Position, Rect, Style, Terminal, TestBackend, WidgetCache};
    /// let cache = WidgetCache::new();
    /// let mut screen = Terminal::new(TestBackend::new(100, 30)).unwrap();
    /// for rows in [["first", "second"], ["first", "new"]] {
    ///     screen.draw(|frame| {
    ///         let area = frame.area();
    ///         cache.render_incremental(rows, area, frame, |old, panel| {
    ///             for (i, text) in rows.iter().enumerate() {
    ///                 if old.is_some_and(|last| last[i] == *text) { continue; }
    ///                 let y = i as u16;
    ///                 let buf = panel.buffer_mut();
    ///                 buf.fill_region(Rect::new(0, y, area.width, 1), Cell::EMPTY);
    ///                 buf.set_str_clipped(Position::new(0, y), area.width, text, Style::new());
    ///             }
    ///         });
    ///     }).unwrap();
    /// }
    /// ```
    pub fn render_incremental(
        &self,
        key: K,
        area: Rect,
        frame: &mut Frame<'_>,
        update: impl FnOnce(Option<&K>, &mut Frame<'_>),
    ) {
        let cursor = self.paint(
            key,
            area,
            frame.layer_bounds(),
            true,
            |surface, clip, retired| frame.copy_layer(surface, clip, retired),
            |surface, old| Frame::paint_layer(surface, |panel| update(old, panel)),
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
        incremental: bool,
        paste: impl FnOnce(&Buffer, Rect, Option<&crate::buffer::LayerSnapshot>),
        draw: impl FnOnce(&mut Buffer, Option<&K>) -> Option<Position>,
    ) -> Option<Position> {
        let clip = area.intersection(bounds);
        if clip.is_empty() {
            return None;
        }
        if let Some(stored) = &*self.entry.borrow() {
            if stored.key == key && stored.area == area && stored.surface.area() == clip {
                paste(&stored.surface, clip, None);
                return stored.cursor;
            }
        }
        // No RefCell borrow across rendering. Keep storage on a key change
        // or resize whenever the backing capacity is sufficient.
        let mut retired = None;
        let mut previous = None;
        let mut surface = if let Some(mut old) = self.entry.take() {
            if old.surface.area() == clip {
                if incremental && old.area == area {
                    old.surface.begin_layer_update();
                    retired = old.surface.layer_snapshot();
                    previous = Some(old.key);
                } else {
                    retired = old.surface.layer_snapshot();
                    old.surface.reset();
                }
            } else {
                old.surface.reset_area(clip);
            }
            old.surface
        } else {
            Buffer::frame(clip)
        };
        let cursor = draw(&mut surface, previous.as_ref());
        if surface.area() != clip {
            // A custom widget can replace its buffer. Never copy outside
            // the promised area or tag an incomplete layer as reusable.
            paste(&surface, clip, None);
            return cursor;
        }
        surface.finish_layer();
        paste(&surface, clip, retired.as_ref());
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
    fn moving_opaque_panels_match_fresh_draws_across_terminals() {
        use crate::{Backend, Color, Modifier, Style, Terminal, TestBackend};
        let cache = WidgetCache::new();
        let mut terminals = [0, 1].map(|_| Terminal::new(TestBackend::new(400, 120)).unwrap());
        let mut last = None;
        for i in 0..216u16 {
            let term = &mut terminals[usize::from(i % 15 < 4)];
            let (w, h) = if i % 89 < 66 { (400, 120) } else { (293, 73) };
            if term.backend().buffer().area() != Rect::new(0, 0, w, h) {
                term.backend_mut().resize(w, h);
            }
            let bounds = Rect::new(0, 0, w, h);
            let area = match i % 47 {
                40..=42 => Rect::new(3, 5, w - 10, h),
                43 => Rect::new(w + 5, 4, 12, 4),
                44.. => bounds,
                _ => Rect::new(0, 2, w, h - 5),
            };
            let clip = bounds.intersection(area);
            let key = i / 17;
            let cursor = !clip.is_empty() && key % 3 != 1;
            let panel = match i % 31 {
                22 => Rect::new(w - 7, h - 5, 20, 12),
                23 => Rect::new(4, 5, 0, 10),
                24 => bounds,
                25 => Rect::new(12, 3, 103, 67),
                _ => Rect::new(91 + i * 7 % 179, i % 5, 305, h - i % 9),
            };
            let fill = match i % 37 {
                30..=32 => Cell::EMPTY,
                33.. => Cell::new('.'),
                _ => Cell {
                    bg: Color::Rgb(35, 75, 200),
                    modifier: Modifier::DIM,
                    ..Cell::new(' ')
                },
            };
            let base = |buf: &mut Buffer| {
                for y in clip.top()..clip.bottom() {
                    let style = Style::new().bg(Color::Indexed(((y + key) % 19) as u8));
                    buf.paint_region(
                        Rect::new(clip.x, y, clip.width, 1),
                        if key % 2 == 0 { 'x' } else { 'o' },
                        style,
                    );
                }
            };
            let before = |buf: &mut Buffer| {
                buf.fill_region(Rect::new(0, 0, w, 1), Cell::new('!'));
            };
            let after = |buf: &mut Buffer| {
                // Write both sides of the unaligned nested fill boundaries.
                let inner = Rect::new(
                    panel.x + 3,
                    panel.y + 2,
                    panel.width.saturating_sub(8),
                    panel.height.saturating_sub(6),
                );
                for x in [
                    inner.x - 1,
                    inner.x,
                    inner.right().saturating_sub(1),
                    inner.right(),
                ] {
                    buf.set_cell(
                        Position::new(x, inner.y + 1),
                        '*',
                        Style::new().fg(Color::Green),
                    );
                }
                buf.fill_region(inner, fill);
                if i % 3 != 0 {
                    buf.set_str(
                        Position::new(panel.x + 2, 11),
                        "Open",
                        Style::new().fg(Color::Yellow),
                    );
                }
                buf.set_str(Position::new(i * 17 % w, i * 13 % h), "drag", Style::new());
            };
            let mut expected = Buffer::empty(bounds);
            if i % 19 == 0 {
                before(&mut expected);
            }
            base(&mut expected);
            expected.fill_region(panel, fill);
            after(&mut expected);
            if i % 53 == 0 {
                cache.clear();
                last = None;
            }
            let mut called = false;
            let frame = term
                .draw(|f| {
                    if i % 19 == 0 {
                        before(f.buffer_mut());
                    }
                    cache.render_with_panel(key, area, f, panel, fill, |layer| {
                        called = true;
                        assert_eq!(layer.area(), clip);
                        base(layer.buffer_mut());
                        if cursor {
                            layer.set_cursor_position(clip.position());
                        }
                    });
                    after(f.buffer_mut());
                })
                .unwrap();
            assert_eq!(called, !clip.is_empty() && last != Some((key, area, clip)));
            if called {
                last = Some((key, area, clip));
            }
            assert_eq!(frame.buffer, &expected, "backing cells at {i}");
            assert_eq!(term.backend().buffer(), &expected, "terminal cells at {i}");
            assert_eq!(term.backend().cursor_visible(), cursor);
            if cursor {
                assert_eq!(
                    term.backend_mut().cursor_position().unwrap(),
                    clip.position()
                );
            }
        }
    }

    #[test]
    fn incremental_frames_match_full_paints_and_never_reuse_prior_overlays() {
        use crate::{Color, Modifier, Style, Terminal, TestBackend};
        let area = Rect::new(0, 0, 400, 120);
        let cache = WidgetCache::new();
        let mut terminals =
            [0, 1].map(|_| Terminal::new(TestBackend::new(area.width, area.height)).unwrap());
        let band = |bounds: Rect, index: u16| {
            Rect::new(bounds.x + 2, bounds.y + 3 + 4 * index, bounds.width - 4, 3)
        };
        let paint = |buf: &mut Buffer, slot: Rect, value: u16| {
            let style = Style::new()
                .fg(Color::Indexed((value % 16) as u8))
                .bg(Color::Rgb(55, 84, 210));
            buf.clear_region(slot);
            buf.paint_region(slot, ' ', style);
            let text = if value % 3 == 0 {
                "long label here"
            } else {
                "ok"
            };
            buf.set_str(slot.position(), text, style.add_modifier(Modifier::BOLD));
        };
        let mut states = [0u16; 16];
        let mut previous = None;
        for i in 0..160u16 {
            let term = &mut terminals[usize::from(i % 9 < 2)];
            let panel = if i % 61 < 46 {
                Rect::new(3, 1, 392, 113)
            } else {
                Rect::new(33, 4, 401, 96)
            };
            let clip = panel.intersection(area);
            if i % 31 == 0 {
                cache.clear();
                previous = None;
            }
            if i % 5 != 0 {
                states[usize::from(i * 7 % 16)] = i;
            }
            let overlays = |buf: &mut Buffer| {
                let r = Rect::new((i * 19) % 361, i % 62, 38, 39);
                let style = Style::new().fg(Color::Red);
                if i % 7 == 1 {
                    buf.set_style_around(area, r, style);
                }
                if i % 3 != 1 {
                    buf.fill_region(r, Cell::new('+'));
                }
                buf.set_str(Position::new(5, 0), "header", style);
            };
            let mut expected = Buffer::empty(area);
            expected.paint_region(clip, '.', Style::new());
            for j in 0..16 {
                paint(&mut expected, band(clip, j), states[usize::from(j)]);
            }
            overlays(&mut expected);
            let prior = previous.filter(|(r, _)| *r == panel).map(|(_, key)| key);
            let mut calls = 0;
            let frame = term
                .draw(|frame| {
                    cache.render_incremental(states, panel, frame, |old, layer| {
                        calls += 1;
                        assert_eq!(old, prior.as_ref());
                        let buf = layer.buffer_mut();
                        if old.is_none() || i % 23 == 1 {
                            buf.reset();
                            buf.paint_region(clip, '.', Style::new());
                        }
                        for j in 0..16 {
                            let index = usize::from(j);
                            if i % 23 == 1 || old.is_none_or(|key| key[index] != states[index]) {
                                paint(buf, band(clip, j), states[index]);
                            }
                        }
                    });
                    overlays(frame.buffer_mut());
                })
                .unwrap();
            assert_eq!(calls, usize::from(prior != Some(states)));
            assert_eq!(frame.buffer, &expected, "backing cells {i}");
            assert_eq!(term.backend().buffer(), &expected, "terminal cells {i}");
            previous = Some((panel, states));
        }
    }

    #[test]
    fn incremental_update_observes_clip_cursor_and_prior_key() {
        use crate::{Backend, Terminal, TestBackend};
        let cache = WidgetCache::new();
        let mut term = Terminal::new(TestBackend::new(20, 5)).unwrap();
        let area = Rect::new(2, 2, 21, 4);
        let start = Position::new(3, 2);
        term.draw(|f| {
            cache.render_frame(1, area, f, |layer| {
                layer.render_widget("abc", area);
                layer.set_cursor_position(start);
            })
        })
        .unwrap();
        assert!(term.backend().cursor_visible());
        term.draw(|f| {
            cache.render_incremental(2, area, f, |old, layer| {
                assert_eq!(old, Some(&1));
                layer.render_widget("z", Rect::new(4, 2, 1, 1));
            })
        })
        .unwrap();
        assert!(!term.backend().cursor_visible());
        let mut expected = Buffer::empty(Rect::new(0, 0, 20, 5));
        "abz".render(area, &mut expected);
        assert_eq!(term.backend().buffer(), &expected);
        term.draw(|f| cache.render_incremental(2, area, f, |_, _| panic!("exact hit")))
            .unwrap();
        term.draw(|f| {
            cache.render_incremental(2, Rect { width: 20, ..area }, f, |old, layer| {
                assert_eq!(old, None);
                assert!(layer.buffer_mut().cells().iter().all(|c| *c == Cell::EMPTY));
                layer.set_cursor_position(start);
            })
        })
        .unwrap();
        assert_eq!(term.backend_mut().cursor_position().unwrap(), start);
        term.draw(|f| {
            cache.render_frame(3, area, f, |layer| {
                assert!(layer.buffer_mut().cells().iter().all(|c| *c == Cell::EMPTY));
            })
        })
        .unwrap();
    }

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
    fn changing_cached_layers_match_full_redraws_across_two_terminals() {
        use crate::{Color, Modifier, Style, Terminal, TestBackend};
        let area = Rect::new(0, 0, 400, 120);
        let mut terminals =
            [0, 1].map(|_| Terminal::new(TestBackend::new(area.width, area.height)).unwrap());
        let cache = WidgetCache::new();
        let nested = WidgetCache::new();
        for i in 0..90u16 {
            let term = &mut terminals[usize::from(i % 7 == 0)];
            let key = i / 2;
            let panel = if (key / 8) % 2 == 0 {
                Rect::new(4, 1, 387, 118)
            } else {
                Rect::new(60, 9, 321, 104)
            };
            let inner = Rect::new(panel.x + 2, panel.y + 3, panel.width - 4, panel.height - 6);
            let title = Position::new(panel.x + 1, panel.y);
            let pos = Position::new(inner.x + key * 5, inner.y + key);
            let active = Rect::new(331 - i, 10, 29, 36);
            let theme = Style::new()
                .fg(Color::Cyan)
                .bg(Color::Indexed((key / 6) as u8));
            let focus = Style::new().add_modifier(Modifier::REVERSED);
            let paint = |buf: &mut Buffer| {
                buf.paint_region(panel, ' ', theme);
                buf.paint_region(inner, ' ', theme.fg(Color::Blue));
                buf.set_str(title, "Calendar", focus);
                for row in (inner.y..inner.bottom()).step_by(7) {
                    buf.paint_region(Rect::new(inner.x, row, inner.width, 1), '·', theme);
                }
                buf.set_str(pos, "Check status", focus);
            };
            let feedback = |buf: &mut Buffer| {
                if i % 3 == 0 {
                    buf.set_style_around(area, active, Style::new().fg(Color::DarkGray));
                }
                if i % 4 != 1 {
                    buf.set_style(active, focus);
                }
                buf.set_cell(Position::new(20, 0), '#', theme);
            };
            let nested_area = Rect::new(panel.x + 1, panel.y + 1, 17, 1);
            let mut expected = Buffer::empty(area);
            paint(&mut expected);
            // A nested opaque cache starts from empty cells, even over a
            // colored panel.
            expected.fill_region(nested_area, Cell::EMPTY);
            expected.set_str(nested_area.position(), "Navigation", Style::new());
            feedback(&mut expected);
            let frame = term
                .draw(|frame| {
                    if i % 5 == 1 {
                        frame.render_widget("covered", inner);
                    }
                    cache.render_frame(key, panel, frame, |layer| {
                        paint(layer.buffer_mut());
                        nested.render_frame(0, nested_area, layer, |label| {
                            label.render_widget("Navigation", nested_area)
                        });
                    });
                    feedback(frame.buffer_mut());
                })
                .unwrap();
            assert_eq!(frame.buffer, &expected, "front frame {i}");
            assert_eq!(term.backend().buffer(), &expected, "visible frame {i}");
        }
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
