//! Coverage and layer storage for [`super::Canvas`].
use rstui_core::{Buffer, Color, Rect, Style};

/// Reusable coverage and color storage for [`Canvas::pixels`](super::Canvas::pixels). Reserve it
/// when creating a screen to avoid heap work on the first draw. Smaller
/// plots and changes of marker reuse the same allocation. The capacity
/// can grow to fit a larger visible area. Drop the value to reclaim it.
///
/// ```
/// use rstui_core::{Buffer, Color, Rect, Widget};
/// use rstui_widgets::canvas::{Canvas, CanvasPixels, Marker, Points};
/// let mut pixels = CanvasPixels::with_capacity(400 * 120);
/// let mut buf = Buffer::empty(Rect::new(0, 0, 400, 120));
/// Canvas::default().marker(Marker::HalfBlock).pixels(&mut pixels)
///     .x_bounds([0., 100.]).y_bounds([0., 100.])
///     .paint(|ctx| ctx.draw(&Points {coords: &[(10., 25.)], color: Color::Cyan}))
///     .render(buf.area(), &mut buf);
/// ```
#[derive(Default)]
pub struct CanvasPixels {
    bits: Vec<[u64; 2]>,
    halves: Vec<[Color; 2]>,
}
impl std::fmt::Debug for CanvasPixels {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CanvasPixels")
            .field("mask_pairs", &self.bits.capacity())
            .field("colors", &self.halves.capacity())
            .finish()
    }
}
impl CanvasPixels {
    /// Reserve enough storage for `cells` terminal cells with any marker.
    /// The count is in cells even for Braille and half-block pixels.
    #[must_use]
    pub fn with_capacity(cells: usize) -> Self {
        Self {
            bits: Vec::with_capacity(cells.div_ceil(64)),
            halves: Vec::with_capacity(cells),
        }
    }

    pub(super) fn limit_retained_size(&mut self) {
        if self.halves.capacity() > 1_048_576 || self.bits.capacity() > 16_384 {
            *self = Self::default();
        }
    }

    // Half-block layers store one pair of colors per visible cell and
    // one coverage pair per 64 cells. Keep the large arrays out of the
    // stack frame of the painter and of callers using prepared storage.
    #[inline(never)]
    pub(super) fn local<const CELLS: usize, const WORDS: usize>(
        words: usize,
        count: usize,
        render: impl FnOnce(&mut [[u64; 2]], &mut [[Color; 2]]),
    ) {
        let mut bits = [[0; 2]; WORDS];
        let mut colors = [[Color::Reset; 2]; CELLS];
        render(&mut bits[..words], &mut colors[..count]);
    }

    pub(super) fn uncached(
        words: usize,
        count: usize,
        render: impl FnOnce(&mut [[u64; 2]], &mut [[Color; 2]]),
    ) {
        // The painter is an arbitrary callback. Do not stack several full
        // screens if it renders more canvases. Nothing is retained here.
        thread_local! {
            static LARGE: std::cell::RefCell<()> = const { std::cell::RefCell::new(()) };
        }
        LARGE.with(|flag| {
            let Ok(_guard) = flag.try_borrow_mut() else {
                return Self::default().draw(words, count, render);
            };
            match count {
                ..=4096 => Self::local::<4096, 64>(words, count, render),
                4097..=16_384 => Self::local::<16_384, 256>(words, count, render),
                _ => Self::local::<48_000, 750>(words, count, render),
            }
        });
    }

    pub(super) fn draw(
        &mut self,
        words: usize,
        count: usize,
        render: impl FnOnce(&mut [[u64; 2]], &mut [[Color; 2]]),
    ) {
        self.bits.clear();
        self.bits.resize(words, [0; 2]);
        // Colors outside this layer's coverage are never read.
        if self.halves.len() < count {
            self.halves.resize(count, [Color::Reset; 2]);
        }
        render(&mut self.bits, &mut self.halves[..count]);
    }
}

// Fully covered images need neither a sparse scan nor per-word clipping.
fn complete_mono(rect: Rect, coverage: &[u64]) -> bool {
    let count = usize::from(rect.width) * usize::from(rect.height);
    let (words, tail) = (count / 32, count % 32);
    count > 0
        && coverage[..words].iter().all(|&word| word == u64::MAX)
        && (tail == 0 || coverage[words] == u64::MAX >> (64 - 2 * tail))
}

// Single-color runs need no per-cell color lookup. Clip each occupied
// row once, even when it spans dozens of coverage words.
pub(super) fn resolve_mono(buf: &mut Buffer, rect: Rect, coverage: &[u64], ink: Color) {
    if complete_mono(rect, coverage) {
        buf.paint_region(rect, '█', Style::new().fg(ink));
        return;
    }
    const GLYPHS: [char; 4] = [' ', '▀', '▄', '█'];
    let width = usize::from(rect.width);
    let mut first = 0;
    for y in rect.top()..rect.bottom() {
        let end = first + width;
        let mut i = first;
        while i < end && coverage[i / 32] == 0 {
            i = (i / 32 + 1) * 32;
        }
        let mut stop = end;
        while i < stop && coverage[(stop - 1) / 32] == 0 {
            stop = (stop - 1) / 32 * 32;
        }
        if i < stop {
            let mut rest = buf.row_slice_mut(
                y,
                rect.x + (i - first) as u16..rect.x + (stop - first) as u16,
            );
            while !rest.is_empty() {
                let len = rest.len().min(32 - i % 32);
                let (row, tail) = rest.split_at_mut(len);
                rest = tail;
                let mask = u64::MAX >> (64 - 2 * len);
                let mut bits = (coverage[i / 32] >> (2 * (i % 32))) & mask;
                if bits == mask {
                    rstui_core::Cell::paint_slice(row, '█', Style::new().fg(ink));
                } else if bits.count_ones() <= 4 {
                    while bits != 0 {
                        let j = bits.trailing_zeros() as usize / 2;
                        row[j].symbol = GLYPHS[((bits >> (j * 2)) & 3) as usize];
                        row[j].fg = ink;
                        bits &= !(3 << (j * 2));
                    }
                } else {
                    for cell in row {
                        let code = bits & 3;
                        if code != 0 {
                            cell.symbol = GLYPHS[code as usize];
                            cell.fg = ink;
                        }
                        bits >>= 2;
                    }
                }
                i += len;
            }
        }
        first = end;
    }
}

// Skip untouched words without borrowing the row. Each occupied word
// can span multiple rows. Limit the mutable slice to its painted range.
pub(super) fn resolve(
    buf: &mut Buffer,
    rect: Rect,
    coverage: &[[u64; 2]],
    halves: &[[Color; 2]],
    background: Option<Color>,
) {
    let width = usize::from(rect.width);
    // Each layer shares the canvas modifiers. A fresh stroke can
    // restore an explicit background over a two-color layer.
    let pair = |cell: &mut rstui_core::Cell, colors: &[Color; 2]| {
        cell.fg = colors[0];
        let solid = colors[0] == colors[1];
        cell.symbol = if solid { '█' } else { '▀' };
        if !solid && colors[1] != Color::Reset {
            cell.bg = colors[1];
        } else if let Some(color) = background {
            cell.bg = color;
        }
    };
    // Only called with a nonempty mixed layer. A complete pair of
    // masks means the row can be copied without testing each pixel.
    let n = halves.len();
    let end = n / 64;
    let tail_mask = u64::MAX >> ((64 - n % 64) % 64);
    if coverage[..end].iter().all(|&v| v == [u64::MAX; 2])
        && coverage[end..].iter().all(|&v| v == [tail_mask; 2])
    {
        for (y, row) in (rect.top()..rect.bottom()).zip(halves.chunks_exact(width)) {
            for (cell, colors) in buf
                .row_slice_mut(y, rect.x..rect.right())
                .iter_mut()
                .zip(row)
            {
                pair(cell, colors);
            }
        }
        return;
    }
    for (word, masks) in coverage.iter().enumerate() {
        let (top, bottom) = (masks[0], masks[1]);
        let mut bits = top | bottom;
        while bits != 0 {
            let offset = bits.trailing_zeros() as usize;
            let i = word * 64 + offset;
            let x = i % width;
            let len = (width - x).min(64 - bits.leading_zeros() as usize - offset);
            let left = rect.x + x as u16;
            let y = rect.y + (i / width) as u16;
            let row = buf.row_slice_mut(y, left..left + len as u16);
            let mask = (u64::MAX >> (64 - len)) << offset;
            let mut selected = bits & mask;
            bits &= !mask;
            if top & bottom & mask == mask {
                for (j, cell) in row.iter_mut().enumerate() {
                    pair(cell, &halves[i + j]);
                }
                continue;
            }
            while selected != 0 {
                let bit = selected & selected.wrapping_neg();
                let j = bit.trailing_zeros() as usize;
                let colors = &halves[word * 64 + j];
                let cell = &mut row[j - offset];
                if top & bottom & bit != 0 {
                    pair(cell, colors);
                } else {
                    if let Some(color) = background {
                        cell.bg = color;
                    }
                    let lower = bottom & bit != 0;
                    cell.fg = colors[usize::from(lower)];
                    cell.symbol = if lower { '▄' } else { '▀' };
                }
                selected &= selected - 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::canvas::{Canvas, CanvasLine, CanvasPixels, Marker, Points};
    use rstui_core::{Buffer, Color, Modifier, Position, Rect, Style, Widget};

    #[test]
    fn inline_and_prepared_layers_agree_on_both_sides_of_every_tier() {
        for (w, h) in [
            (32, 32),
            (41, 25),
            (64, 64),
            (241, 17),
            (128, 128),
            (113, 145),
            (400, 120),
            (401, 120),
        ] {
            let rect = Rect::new(5, 2, w, h);
            let mut a = Buffer::empty(rect);
            let mut b = Buffer::empty(rect);
            let row = vec![Color::Green; usize::from(w)];
            let mut pixels = CanvasPixels::with_capacity(usize::from(w) * usize::from(h));
            for (buf, reuse) in [(&mut a, false), (&mut b, true)] {
                let canvas = Canvas::default().marker(Marker::HalfBlock);
                let canvas = if reuse {
                    canvas.pixels(&mut pixels)
                } else {
                    canvas
                };
                canvas
                    .paint(|ctx| {
                        for y in 0..usize::from(h) * 2 {
                            ctx.painter.paint_row(0, y, &row);
                        }
                        ctx.layer();
                        ctx.painter.paint_pixel(0, 0, Color::Yellow);
                        ctx.painter.paint_pixel(
                            usize::from(w) - 1,
                            usize::from(h) * 2 - 1,
                            Color::Blue,
                        );
                    })
                    .render(rect, buf);
            }
            assert_eq!(a, b);
            assert_eq!(
                a.get(Position::new(rect.right() - 1, rect.bottom() - 1))
                    .unwrap()
                    .fg,
                Color::Blue
            );
        }
    }

    #[test]
    fn fully_covered_layers_match_partial_composition_at_word_edges() {
        for width in [1, 15, 16, 31, 32, 33, 63, 64, 65, 400] {
            let rect = Rect::new(3, 7, width, 3);
            let crop = Rect::new(3, 8, width, 2);
            let mut seed = rstui_core::Cell::new('~');
            seed.apply_style(Style::new().bg(Color::Red).add_modifier(Modifier::BOLD));
            for mono in [false, true] {
                for background in [None, Some(Color::Yellow)] {
                    let mut actual = Buffer::filled(crop, seed);
                    let mut expected = actual.clone();
                    let mut canvas = Canvas::default().marker(Marker::HalfBlock);
                    if mono {
                        canvas = canvas.single_ink(Color::Blue);
                    }
                    if let Some(bg) = background {
                        canvas = canvas.background(Style::new().bg(bg));
                    }
                    canvas
                        .paint(|ctx| {
                            for y in 0..3 {
                                for x in 0..usize::from(width) {
                                    let bottom = [Color::Reset, Color::Green, Color::Blue][x % 3];
                                    ctx.painter.paint_pixel(x, 2 * y, Color::Blue);
                                    ctx.painter.paint_pixel(x, 2 * y + 1, bottom);
                                    let mut style = Style::new().fg(Color::Blue);
                                    if let Some(bg) = background {
                                        style = style.bg(bg);
                                    }
                                    let solid = mono || bottom == Color::Blue;
                                    if !solid && bottom != Color::Reset {
                                        style = style.bg(bottom);
                                    }
                                    expected.set_cell(
                                        Position::new(3 + x as u16, 7 + y as u16),
                                        if solid { '█' } else { '▀' },
                                        style,
                                    );
                                }
                            }
                            ctx.layer();
                            ctx.painter.paint_pixel(0, 3, Color::Blue);
                        })
                        .render(rect, &mut actual);
                    let mut style = Style::new().fg(Color::Blue);
                    if let Some(bg) = background {
                        style = style.bg(bg);
                    }
                    expected.set_cell(Position::new(3, 8), '▄', style);
                    assert_eq!(expected.cells(), actual.cells());
                }
            }
        }
    }

    #[test]
    fn half_layers_match_a_per_cell_reference_across_clips_and_resizes() {
        use rstui_core::Cell;
        let mut rng = 0xC0FFEE_u32;
        let mut pick = |n: usize| {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            (rng >> 5) as usize % n
        };
        let mut pixels = CanvasPixels::with_capacity(400 * 120);
        let palette = [
            Color::Reset,
            Color::Red,
            Color::Indexed(7),
            Color::Rgb(20, 160, 218),
        ];
        for (w, h) in [
            (1, 1),
            (17, 5),
            (31, 40),
            (32, 33),
            (33, 32),
            (63, 23),
            (65, 31),
            (400, 120),
            (71, 17),
        ] {
            let area = Rect::new(5, 7, w, h);
            let crop = Rect::new(6, 9, w.saturating_sub(5), h.saturating_sub(3));
            for clip in [area, crop, Rect::new(0, 0, 4, 4)] {
                let visible = area.intersection(clip);
                for background in [
                    Style::new(),
                    Style::new().bg(Color::Cyan).remove_modifier(Modifier::BOLD),
                ] {
                    let mut seed = Cell::new('~');
                    seed.apply_style(
                        Style::new()
                            .fg(Color::Green)
                            .bg(Color::Magenta)
                            .add_modifier(Modifier::BOLD),
                    );
                    let mut expected = Buffer::filled(clip, seed);
                    let mut actual = expected.clone();
                    expected.set_style(area, background);
                    let mut halves = vec![[None, None]; usize::from(w) * usize::from(h)];
                    Canvas::default()
                        .pixels(&mut pixels)
                        .marker(Marker::HalfBlock)
                        .background(background)
                        .paint(|ctx| {
                            for layer in 0..5 {
                                // Mix overdraw, sparse layers and a completely empty one.
                                halves.fill([None, None]);
                                let count = match layer {
                                    0 => halves.len() * 3,
                                    1 => 0,
                                    _ => 389,
                                };
                                for _ in 0..count {
                                    let x = pick(usize::from(w) + 2);
                                    let y = pick(usize::from(h) * 2 + 2);
                                    let color = palette[pick(palette.len())];
                                    ctx.painter.paint_pixel(x, y, color);
                                    if x < usize::from(w) && y / 2 < usize::from(h) {
                                        halves[y / 2 * usize::from(w) + x][y % 2] = Some(color);
                                    }
                                }
                                for y in visible.y..visible.bottom() {
                                    for x in visible.x..visible.right() {
                                        let [top, bottom] = halves[usize::from(y - area.y)
                                            * usize::from(w)
                                            + usize::from(x - area.x)];
                                        let cell = expected.get_mut(Position::new(x, y)).unwrap();
                                        if let Some(color) = top {
                                            cell.symbol = '▀';
                                            cell.apply_style(background.fg(color));
                                        }
                                        if let Some(color) = bottom {
                                            if top.is_none() {
                                                cell.symbol = '▄';
                                                cell.apply_style(background.fg(color));
                                            } else if top == bottom {
                                                cell.symbol = '█';
                                            } else if color != Color::Reset {
                                                cell.bg = color;
                                            }
                                        }
                                    }
                                }
                                if layer < 4 {
                                    ctx.layer();
                                }
                            }
                        })
                        .render(area, &mut actual);
                    assert_eq!(actual, expected, "{area:?} on {clip:?}");
                }
            }
        }
    }

    #[test]
    fn single_ink_overrides_only_shape_colors_and_a_later_marker_restores_them() {
        let area = Rect::new(0, 0, 5, 3);
        for (reset, symbol, color) in [(false, '▄', Color::Yellow), (true, '•', Color::Red)] {
            let mut buf = Buffer::empty(area);
            let plot = Canvas::default()
                .x_bounds([0., 4.])
                .y_bounds([0., 2.])
                .single_ink(Color::Yellow)
                .paint(|ctx| {
                    ctx.draw(&Points {
                        coords: &[(0., 0.)],
                        color: Color::Red,
                    });
                    ctx.draw(&CanvasLine {
                        x1: 0.,
                        y1: 2.,
                        x2: 4.,
                        y2: 2.,
                        color: Color::Blue,
                    });
                    ctx.print_runs(2., 1., [("!", Style::new().fg(Color::Green))]);
                });
            let plot = if reset {
                plot.marker(Marker::Dot)
            } else {
                plot
            };
            plot.render(area, &mut buf);
            let cell = buf.get(Position::new(0, 2)).unwrap();
            assert_eq!((cell.symbol, cell.fg), (symbol, color));
            assert_eq!(
                buf.get(Position::new(4, 0)).unwrap().fg,
                if reset { Color::Blue } else { Color::Yellow }
            );
            assert_eq!(buf.get(Position::new(2, 1)).unwrap().fg, Color::Green);
        }
    }

    #[test]
    fn coordinates_past_the_terminal_limit_do_not_wrap_into_the_buffer() {
        let area = Rect {
            x: u16::MAX - 3,
            y: u16::MAX - 3,
            width: 6,
            height: 6,
        };
        for marker in [
            Marker::Braille,
            Marker::Block,
            Marker::Dot,
            Marker::HalfBlock,
        ] {
            let mut buf = Buffer::empty(Rect::new(area.x, area.y, 3, 3));
            let blank = buf.clone();
            Canvas::default()
                .marker(marker)
                .x_bounds([0., 1.])
                .y_bounds([0., 1.])
                .paint(|ctx| {
                    ctx.draw(&Points {
                        coords: &[(1., 0.), (1., 1.), (0., 0.)],
                        color: Color::Green,
                    });
                    ctx.print_str(1., 0., "outside");
                    ctx.painter.paint_pixel(usize::MAX, usize::MAX, Color::Red);
                })
                .render(area, &mut buf);
            assert_eq!(buf, blank);
        }
    }

    #[test]
    fn clipping_a_row_of_pixels_matches_point_drawing_with_all_markers() {
        let area = Rect::new(8, 4, 401, 13);
        let colors = (0..825)
            .map(|i| Color::Indexed(i as u8))
            .collect::<Vec<_>>();
        for clip in [
            area,
            Rect::new(12, 7, 129, 5),
            Rect::new(1, 1, 12, 6),
            Rect::ZERO,
        ] {
            for marker in [
                None,
                Some(Marker::HalfBlock),
                Some(Marker::Braille),
                Some(Marker::Block),
                Some(Marker::Dot),
            ] {
                let draw = |batch: bool| {
                    let mut buf = Buffer::filled(clip, rstui_core::Cell::new('~'));
                    let plot = Canvas::default().paint(|ctx| {
                        for (x, n) in [(0, 0), (35, 68), (29, 793), (0, 825), (395, 50), (811, 1)] {
                            for y in (0..55).step_by(3) {
                                let row = &colors[..n];
                                if batch {
                                    ctx.painter.paint_row(x, y, row);
                                } else {
                                    for (i, &color) in row.iter().enumerate() {
                                        ctx.painter.paint_pixel(x + i, y, color);
                                    }
                                }
                            }
                            ctx.layer();
                        }
                        ctx.painter.paint_row(usize::MAX, 0, &colors);
                        ctx.painter.paint_row(0, usize::MAX, &colors);
                    });
                    let plot = if let Some(marker) = marker {
                        plot.marker(marker)
                    } else {
                        plot.single_ink(Color::Red)
                    };
                    plot.render(area, &mut buf);
                    buf
                };
                assert_eq!(draw(true), draw(false), "{marker:?} in {clip:?}");
            }
        }
    }
}
