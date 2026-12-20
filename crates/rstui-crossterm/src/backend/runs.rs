//! Coalesce adjacent ASCII cells of one style and repeated line glyphs. On dense RGB tables and
//! split views a few styles can alternate hundreds of times per frame.
//! Within a synchronized update we can visit disjoint runs by style.
//! Keep both ends in place for cursor parity. No state survives a draw.

use super::{Buffer, Cell, Color, Position, io};
use crate::scroll::Row;
use rstui_core::Rect;

const LIMIT: usize = 192;
const TEXT: usize = 2048;
const PALETTE: usize = 12;
// A small run of identical, unchanged ASCII is cheaper than CHA or CUP.
const MAX_GAP: usize = 4;

#[derive(Clone, Copy)]
struct Run<'a> {
    cell: &'a Cell,
    pos: Position,
    offset: u16,
    next: u16,
}

const EMPTY_RUN: Run<'static> = Run {
    cell: &Cell::EMPTY,
    pos: Position::new(0, 0),
    offset: 0,
    next: 0,
};

#[derive(Clone, Copy, Default)]
struct Chain {
    head: u16,
    tail: u16,
}

// In an internal cell diff, each vertical frame edge occupies one cell.
// Keep it as its own empty-text Run so the emitter uses the cell's UTF-8
// spelling and advances one column. Never append ASCII to that run.
fn edge(symbol: char) -> bool {
    matches!(symbol, '│' | '┃' | '║')
}

fn same_style(a: &Cell, b: &Cell) -> bool {
    a.fg == b.fg && a.bg == b.bg && a.modifier == b.modifier
}

// The first chain always starts at zero. On a miss ignore all links.
fn link(runs: &mut [Run<'_>]) -> bool {
    if runs.len() < 16 {
        return false;
    }
    let mut chains = [Chain::default(); PALETTE];
    let mut used = 0;
    let mut active = 0;
    let mut rgb_changes = 0;
    let last = runs.len() - 1;
    for i in 0..last {
        let cell = runs[i].cell;
        if i == 0 || !same_style(runs[i - 1].cell, cell) {
            if i > 0 {
                let last = runs[i - 1].cell;
                if (last.fg != cell.fg && matches!(cell.fg, Color::Rgb(..)))
                    || (last.bg != cell.bg && matches!(cell.bg, Color::Rgb(..)))
                {
                    rgb_changes += 1;
                }
            }
            active = chains[..used]
                .iter()
                .position(|c| same_style(runs[usize::from(c.head)].cell, cell))
                .unwrap_or(used);
            if active == used {
                if used == PALETTE {
                    return false;
                }
                chains[active] = Chain {
                    head: i as u16,
                    tail: i as u16,
                };
                used += 1;
                continue;
            }
        }
        runs[usize::from(chains[active].tail)].next = i as u16;
        chains[active].tail = i as u16;
    }
    // Avoid spending extra cursor moves on short or mostly unique runs.
    if rgb_changes < used * 2 + 4 {
        return false;
    }
    for i in 0..used {
        runs[usize::from(chains[i].tail)].next = if i + 1 < used {
            chains[i + 1].head
        } else {
            last as u16
        };
    }
    runs[last].next = runs.len() as u16;
    true
}

// The offset of the last cell is measured in columns, independent of
// the UTF-8 byte length. An empty slice emits one cell from its symbol.
type Emit<'a> = dyn FnMut(Position, &Cell, &[u8], u16) -> io::Result<()> + 'a;

fn flush(runs: &mut [Run<'_>], text: &[u8], sorted: bool, emit: &mut Emit<'_>) -> io::Result<()> {
    let linked = sorted && link(runs);
    let mut index = 0;
    while let Some(run) = runs.get(index) {
        let start = usize::from(run.offset);
        let end = runs
            .get(index + 1)
            .map_or(text.len(), |r| usize::from(r.offset));
        emit(
            run.pos,
            run.cell,
            &text[start..end],
            (end - start).saturating_sub(1) as u16,
        )?;
        index = if linked {
            usize::from(run.next)
        } else {
            index + 1
        };
    }
    Ok(())
}

pub(super) fn clustered<'a>(
    cells: impl IntoIterator<Item = (Position, &'a Cell)>,
    surface: Option<&Buffer>,
    emit: &mut Emit<'_>,
) -> io::Result<()> {
    // Five KiB of fixed scratch on a 64-bit target, independent of screen size.
    let mut runs = [EMPTY_RUN; LIMIT];
    let mut text = [0; TEXT];
    let (mut n, mut bytes) = (0, 0);
    let mut sorted = true;
    let mut last = Position::new(0, 0);
    let mut previous = &Cell::EMPTY;
    for (pos, cell) in cells {
        let ascii = matches!(cell.symbol, ' '..='~');
        if !ascii && (surface.is_none() || !edge(cell.symbol)) {
            // This glyph remains a hard boundary. A surface diff can
            // still group the complete runs preceding it. Both ends
            // stay in place so the cursor at the boundary is unchanged.
            flush(
                &mut runs[..n],
                &text[..bytes],
                sorted && surface.is_some(),
                emit,
            )?;
            emit(pos, cell, &[], 0)?;
            (n, bytes, sorted) = (0, 0, true);
            continue;
        }
        if n == LIMIT || bytes == TEXT {
            flush(&mut runs[..n], &text[..bytes], sorted, emit)?;
            (n, bytes, sorted) = (0, 0, true);
        }
        let mut join = false;
        if n != 0
            && pos.y == last.y
            && pos.x > last.x
            && ascii
            && previous.symbol.is_ascii()
            && same_style(previous, cell)
        {
            let gap = usize::from(pos.x - last.x - 1);
            join = gap == 0;
            if (1..=MAX_GAP).contains(&gap) && bytes + gap < TEXT {
                if let Some(surface) = surface {
                    // A short unchanged ASCII gap is cheaper to repaint than
                    // to skip with CHA or CUP. Do not synthesize any cells
                    // from an arbitrary iterator supplied to Backend::draw.
                    let bridge = surface.row_slice(pos.y, last.x + 1..pos.x);
                    if bridge.len() == gap
                        && bridge
                            .iter()
                            .all(|c| matches!(c.symbol, ' '..='~') && same_style(c, cell))
                    {
                        for c in bridge {
                            text[bytes] = c.symbol as u8;
                            bytes += 1;
                        }
                        join = true;
                    }
                }
            }
        }
        if !join {
            sorted &= n == 0 || (last.y, last.x) < (pos.y, pos.x);
            runs[n] = Run {
                cell,
                pos,
                offset: bytes as u16,
                next: 0,
            };
            n += 1;
            previous = cell;
        }
        last = pos;
        if ascii {
            text[bytes] = cell.symbol as u8;
            bytes += 1;
        }
    }
    flush(&mut runs[..n], &text[..bytes], sorted, emit)
}

/// Scan the exposed parts of each row as slices. Group adjacent printable
/// ASCII changes without synthesizing and then unpacking a Position for
/// each character. Only bridge short, unchanged gaps of the same style.
pub(super) fn partial(
    previous: &Buffer,
    current: &Buffer,
    covered: Rect,
    emit: &mut Emit<'_>,
) -> io::Result<()> {
    let area = current.area();
    debug_assert_eq!(previous.area(), area);
    debug_assert_eq!(area.intersection(covered), covered);
    let rows = (area.y..area.bottom()).flat_map(|y| {
        let (left, right) = if (covered.y..covered.bottom()).contains(&y) {
            (covered.x, covered.right())
        } else {
            (area.right(), area.right())
        };
        [area.x..left, right..area.right()]
            .into_iter()
            .map(move |cols| {
                let pos = Position::new(cols.start, y);
                Row {
                    pos,
                    current: current.row_slice(y, cols.clone()),
                    prior: previous.row_slice(y, cols),
                    exposed: false,
                }
            })
    });
    scan(rows, emit)
}

pub(super) fn full(previous: &Buffer, current: &Buffer, emit: &mut Emit<'_>) -> io::Result<()> {
    full_impl::<false>(previous, current, emit)
}

// Ordinary backends must produce exactly the same bytes as drawing
// the individual cells in order. Still lower the per-cell cost of
// contiguous runs without speculating over any unchanged cells.
pub(super) fn full_ordered(
    previous: &Buffer,
    current: &Buffer,
    emit: &mut Emit<'_>,
) -> io::Result<()> {
    full_impl::<true>(previous, current, emit)
}

fn full_impl<const ORDERED: bool>(
    previous: &Buffer,
    current: &Buffer,
    emit: &mut Emit<'_>,
) -> io::Result<()> {
    let Some(ranges) = current.comparison_ranges(previous) else {
        if ORDERED {
            for (pos, cell) in current.diff_iter(previous) {
                emit(pos, cell, &[], 0)?;
            }
            return Ok(());
        }
        return clustered(current.diff_iter(previous), Some(current), emit);
    };
    let area = current.area();
    let width = usize::from(area.width);
    scan_rows::<ORDERED>(
        ranges.map(|range| {
            let pos = Position::new(
                area.x + (range.start % width) as u16,
                area.y + (range.start / width) as u16,
            );
            Row {
                pos,
                current: &current.cells()[range.clone()],
                prior: &previous.cells()[range],
                exposed: false,
            }
        }),
        emit,
    )
}

// A newly exposed pane often starts with a long run of plain spaces
// on a new background. Match its RGB channels together. A different
// background is sufficient to prove a change, regardless of the old
// glyph or attributes. Stop at the first uncertainty so the general
// scan below still decides whether to bridge a short unchanged gap.
#[inline(never)]
fn changed_blanks(first: &Cell, row: &[Cell], prior: &[Cell], exposed: bool) -> usize {
    let Cell {
        symbol: ' ',
        fg: Color::Reset,
        bg: Color::Rgb(r, g, b),
        modifier: rstui_core::Modifier::EMPTY,
    } = *first
    else {
        return 0;
    };
    let same_bg = |c: &Cell| matches!(c.bg, Color::Rgb(x,y,z) if [x,y,z] == [r,g,b]);
    row.iter()
        .zip(prior)
        .take_while(|&(new, old)| {
            new.symbol == ' '
                && new.fg == Color::Reset
                && new.modifier == rstui_core::Modifier::EMPTY
                && same_bg(new)
                && (exposed || !same_bg(old))
        })
        .count()
}

pub(super) fn scan<'a>(rows: impl Iterator<Item = Row<'a>>, emit: &mut Emit<'_>) -> io::Result<()> {
    scan_rows::<false>(rows, emit)
}

fn scan_rows<'a, const ORDERED: bool>(
    rows: impl Iterator<Item = Row<'a>>,
    emit: &mut Emit<'_>,
) -> io::Result<()> {
    let mut runs = [EMPTY_RUN; LIMIT];
    let mut text = [0; TEXT];
    let (mut n, mut bytes) = (0, 0);
    for Row {
        pos: Position { x: begin, y },
        current: row,
        prior,
        exposed,
    } in rows
    {
        debug_assert_eq!(row.len(), prior.len());
        // A full-width row often stays identical in a document repaint.
        // Skip it with slice equality. Avoid a second comparison pass for
        // short spans or for scroll and clustered output.
        if ORDERED && row.len() >= 64 && !exposed && row == prior {
            continue;
        }
        let mut x = 0;
        while x < row.len() {
            if !exposed {
                let Some(skip) = row[x..].iter().zip(&prior[x..]).position(|(a, b)| a != b) else {
                    break;
                };
                x += skip;
            }
            let pos = Position::new(begin + x as u16, y);
            let cell = &row[x];
            let ascii = matches!(cell.symbol, ' '..='~');
            if !ascii && (ORDERED || !edge(cell.symbol)) {
                // Don't discard a whole group of style links at the
                // first Unicode glyph after a run of rows.
                flush(&mut runs[..n], &text[..bytes], true, emit)?;
                (n, bytes) = (0, 0);
                if matches!(cell.symbol, '\u{2500}'..='\u{259f}') && row.get(x + 1) == Some(cell) {
                    // A repeated horizontal rule is a run of identical,
                    // three-byte glyphs. Preserve its UTF-8 spelling and
                    // never speculate across an unchanged or styled cell.
                    let count = row[x + 1..]
                        .iter()
                        .zip(&prior[x + 1..])
                        .take(TEXT / 3 - 1)
                        .take_while(|(new, old)| *new == cell && (exposed || *old != cell))
                        .count()
                        + 1;
                    if count > 1 {
                        cell.symbol.encode_utf8(&mut text[..3]);
                        let mut size = 3;
                        while size < 3 * count {
                            let more = size.min(3 * count - size);
                            text.copy_within(..more, size);
                            size += more;
                        }
                        emit(pos, cell, &text[..size], (count - 1) as u16)?;
                        x += count;
                        continue;
                    }
                }
                emit(pos, cell, &[], 0)?;
                x += 1;
                continue;
            }
            if !ORDERED {
                if n == LIMIT || bytes == TEXT {
                    flush(&mut runs[..n], &text[..bytes], true, emit)?;
                    (n, bytes) = (0, 0);
                }
                runs[n] = Run {
                    cell,
                    pos,
                    offset: bytes as u16,
                    next: 0,
                };
                n += 1;
                if !ascii {
                    x += 1;
                    continue;
                }
            }
            let start = bytes;
            if cell.symbol == ' ' && row.len() - x >= 12 {
                let stop = row.len().min(x + TEXT - bytes);
                let extra = changed_blanks(cell, &row[x + 1..stop], &prior[x + 1..stop], exposed);
                text[bytes..bytes + extra].fill(b' ');
                bytes += extra;
                x += extra;
            }
            text[bytes] = cell.symbol as u8;
            // Only the clustered writer may bridge a short unchanged
            // gap. Keep the cursor at the last changed glyph either way.
            let mut written = 1;
            for (i, ((new, old), byte)) in row[x + 1..]
                .iter()
                .zip(&prior[x + 1..])
                .zip(&mut text[bytes + 1..])
                .enumerate()
            {
                if !matches!(new.symbol, ' '..='~') || !same_style(new, cell) {
                    break;
                }
                if exposed || new != old {
                    written = i + 2;
                } else if ORDERED || i + 2 - written > MAX_GAP {
                    break;
                }
                *byte = new.symbol as u8;
            }
            x += written;
            bytes += written;
            if ORDERED {
                emit(pos, cell, &text[start..bytes], (bytes - start - 1) as u16)?;
                bytes = 0;
            }
        }
    }

    flush(&mut runs[..n], &text[..bytes], true, emit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CrosstermBackend;
    use rstui_core::{Backend, Modifier};

    type Change = (Position, Cell);

    fn data(n: usize) -> Vec<Change> {
        (0..n)
            .map(|i| {
                let style = i / 6 % 5;
                (
                    Position::new((i % 96) as u16, (i / 96) as u16),
                    Cell {
                        symbol: char::from(b'a' + (i % 26) as u8),
                        fg: Color::Rgb(style as u8, 103, 244),
                        bg: Color::Rgb(9, 10, 11),
                        modifier: if style == 2 {
                            Modifier::BOLD
                        } else {
                            Modifier::EMPTY
                        },
                    },
                )
            })
            .collect()
    }

    fn expand(input: &[Change]) -> Vec<Change> {
        let mut output = Vec::new();
        clustered(
            input.iter().map(|(p, c)| (*p, c)),
            None,
            &mut |pos, cell, text, _| {
                if text.is_empty() {
                    output.push((pos, *cell));
                }
                for (i, &b) in text.iter().enumerate() {
                    output.push((
                        Position::new(pos.x + i as u16, pos.y),
                        Cell {
                            symbol: char::from(b),
                            ..*cell
                        },
                    ));
                }
                Ok(())
            },
        )
        .unwrap();
        output
    }

    #[test]
    fn grouping_preserves_all_updates_and_cursor_at_batch_boundaries() {
        for n in [
            0,
            1,
            6,
            110,
            LIMIT * 6 - 1,
            LIMIT * 6,
            LIMIT * 6 + 1,
            TEXT * 4 + 17,
        ] {
            let input = data(n);
            let mut output = expand(&input);
            assert_eq!(output.len(), input.len());
            assert_eq!(output.first(), input.first());
            assert_eq!(output.last(), input.last());
            if n >= 110 {
                assert_ne!(output, input);
            }
            output.sort_unstable_by_key(|(pos, _)| (pos.y, pos.x));
            assert_eq!(input, output);
        }
        for n in [TEXT - 1, TEXT, TEXT + 1, TEXT * 2] {
            let input: Vec<_> = (0..n)
                .map(|i| (Position::new(u16::MAX - (n - 1 - i) as u16, 0), Cell::EMPTY))
                .collect();
            assert_eq!(expand(&input), input);
        }
    }

    #[test]
    fn preserve_input_order_for_overlaps_controls_and_small_color_savings() {
        let check = |input: Vec<Change>| assert_eq!(expand(&input), input);
        let mut input = data(512);
        input[100].0 = input[99].0;
        check(input);
        let mut input = data(512);
        input.swap(0, 400);
        check(input);
        for ch in ['\n', '\x1b', '\u{301}', '界', 'é', '│', '┃', '║', '\u{7f}'] {
            let mut input = data(512);
            input[510].1.symbol = ch;
            check(input);
        }
        let mut input = data(512);
        for (i, (_, cell)) in input.iter_mut().enumerate() {
            cell.fg = Color::Rgb(i as u8, 99, 9);
        }
        check(input);
        let mut input = data(512);
        for (_, cell) in &mut input {
            cell.fg = Color::Reset;
        }
        check(input);
    }

    #[test]
    fn gap_repaint_requires_proven_printable_cells_of_the_same_style() {
        let encode = |surface: Option<&Buffer>, distance: u16| {
            let from = Position::new(11, 7);
            let to = Position::new(11 + distance, 7);
            let a = Cell::new('a');
            let b = Cell::new('b');
            let mut output = Vec::new();
            clustered(
                [(from, &a), (to, &b)],
                surface,
                &mut |position, _, text, _| {
                    output.push((position.x, text.to_vec()));
                    Ok(())
                },
            )
            .unwrap();
            output
        };
        let mut buf = Buffer::filled(Rect::new(11, 7, 8, 1), Cell::new('.'));
        let expected = vec![(11, b"a".to_vec()), (16, b"b".to_vec())];
        assert_eq!(encode(None, 5), expected);
        assert_eq!(encode(Some(&buf), 5), vec![(11, b"a....b".to_vec())]);
        assert_eq!(encode(Some(&buf), 6), encode(None, 6));
        for gap in [
            Cell::new('界'),
            Cell::new('\x1b'),
            Cell {
                bg: Color::Blue,
                ..Cell::EMPTY
            },
        ] {
            *buf.get_mut(Position::new(14, 7)).unwrap() = gap;
            assert_eq!(encode(Some(&buf), 5), expected);
        }
    }

    #[test]
    fn a_unicode_boundary_keeps_the_preceding_group_and_both_endpoints() {
        let area = Rect::new(7, 5, 3, 48);
        let old = Buffer::filled(area, Cell::new('.'));
        let mut next = old.clone();
        for y in area.y..area.bottom() {
            for (x, red) in [(7, 20), (8, 60)] {
                *next.get_mut(Position::new(x, y)).unwrap() = Cell {
                    symbol: if x == 7 { '│' } else { ' ' },
                    fg: Color::Rgb(red, 100, 155),
                    ..Cell::EMPTY
                };
            }
        }
        let end = Position::new(9, area.bottom() - 1);
        *next.get_mut(end).unwrap() = Cell::new('✓');
        for rows in [true, false] {
            let mut changes = Vec::new();
            let mut emit = |pos: Position, cell: &Cell, _: &[u8], _: u16| {
                changes.push((pos, *cell));
                Ok(())
            };
            if rows {
                full(&old, &next, &mut emit).unwrap();
            } else {
                clustered(next.diff_iter(&old), Some(&next), &mut emit).unwrap();
            }
            assert_eq!(changes[0].0, Position::new(7, 5));
            assert_eq!(changes[1].0, Position::new(7, 6));
            assert_eq!(changes[95].0, Position::new(8, end.y));
            assert_eq!(changes[96].0, end);
            let mut patched = old.clone();
            for (pos, cell) in changes {
                *patched.get_mut(pos).unwrap() = cell;
            }
            assert_eq!(patched.cells(), next.cells());
        }
    }

    #[test]
    fn partial_rows_bridge_only_short_uniform_gaps_outside_the_copy() {
        let area = Rect::new(3, 9, 19, 1);
        let last = Buffer::filled(area, Cell::new('.'));
        let mut view = last.clone();
        for x in [3, 8, 14, 17, 20] {
            *view.get_mut(Position::new(x, 9)).unwrap() = Cell::new('x');
        }
        // There are four, five, two and two cells between changes. A
        // retained rectangle and a different foreground both stop a run.
        view.get_mut(Position::new(19, 9)).unwrap().fg = Color::Cyan;
        let mut old = last.clone();
        old.get_mut(Position::new(19, 9)).unwrap().fg = Color::Cyan;
        let mut output = Vec::new();
        partial(&old, &view, Rect::new(15, 9, 2, 1), &mut |p, _, text, _| {
            output.push((p.x, text.to_vec()));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            output,
            vec![
                (3, b"x....x".to_vec()),
                (14, vec![b'x']),
                (17, vec![b'x']),
                (20, vec![b'x'])
            ]
        );
    }

    #[test]
    fn tinted_vertical_edges_group_as_individual_cells_between_ascii_runs() {
        let area = Rect::new(5, 3, 8, 134);
        let old = Buffer::filled(area, Cell::new('.'));
        let mut view = old.clone();
        for y in area.y..area.bottom() {
            for (i, symbol) in ['a', '│', 'x', '┃', '║', ' ', 'b', '║']
                .into_iter()
                .enumerate()
            {
                let pos = Position::new(area.x + i as u16, y);
                *view.get_mut(pos).unwrap() = Cell {
                    symbol,
                    // Same-style ASCII neighbors must not merge into a stroke.
                    fg: if (1..=3).contains(&i) {
                        Color::Rgb(33, 1, 1)
                    } else {
                        Color::Rgb(3, 8, 8)
                    },
                    ..Cell::EMPTY
                };
            }
        }
        for mode in 0..3 {
            let mut patched = old.clone();
            let mut last = None;
            let mut prev = Color::Reset;
            let mut styles = 0;
            let mut count = 0;
            let mut emit = |pos: Position, style: &Cell, text: &[u8], _: u16| {
                if prev != style.fg {
                    prev = style.fg;
                    styles += 1;
                }
                assert_eq!(text.is_empty(), edge(style.symbol));
                for i in 0..text.len().max(1) {
                    let p = Position::new(pos.x + i as u16, pos.y);
                    let symbol = text.get(i).copied().map_or(style.symbol, char::from);
                    let to = patched.get_mut(p).unwrap();
                    assert_eq!(to.symbol, '.');
                    *to = Cell { symbol, ..*style };
                    last = Some(p);
                    count += 1;
                }
                Ok(())
            };
            if mode == 0 {
                partial(
                    &old,
                    &view,
                    Rect::new(area.x, area.y, 0, area.height),
                    &mut emit,
                )
                .unwrap();
            } else if mode == 1 {
                full(&old, &view, &mut emit).unwrap();
            } else {
                clustered(view.diff_iter(&old), Some(&view), &mut emit).unwrap();
            }
            assert_eq!(patched.cells(), view.cells());
            assert_eq!(
                last,
                Some(Position::new(area.right() - 1, area.bottom() - 1))
            );
            assert_eq!(count, view.cells().len());
            assert!(styles < 30, "{styles}");
        }
    }
    #[test]
    fn partial_rows_restore_exact_cells_and_cursor_across_batches() {
        let area = Rect::new(41, 47, 2 * TEXT as u16 + 23, 7);
        let old = Buffer::filled(area, Cell::new('.'));
        for covered in [
            area,
            Rect::new(55, 48, 16, 3),
            Rect::new(41, 50, 1, 1),
            Rect::new(43, 47, 10, 7),
        ] {
            let mut view = old.clone();
            let mut last_change = None;
            let mut special = Vec::new();
            for y in area.y..area.bottom() {
                for x in area.x..area.right() {
                    let p = Position::new(x, y);
                    if covered.contains(p) || (y > area.y && x % 17 == 0) {
                        continue;
                    }
                    let cell = if y == area.y {
                        Cell::new('z')
                    } else if y % 3 == 0 && x % 421 == 0 {
                        special.push(p);
                        Cell::new(if x % 2 == 0 { '界' } else { '\x1b' })
                    } else {
                        Cell {
                            symbol: char::from(b'A' + (x % 26) as u8),
                            fg: Color::Rgb((x / 3 % 4) as u8, 12, 44),
                            bg: Color::Rgb(10, 20, 30),
                            modifier: if x % 2 == 0 {
                                Modifier::BOLD
                            } else {
                                Modifier::EMPTY
                            },
                        }
                    };
                    *view.get_mut(p).unwrap() = cell;
                    last_change = Some(p);
                }
            }
            let mut patched = old.clone();
            let mut cursor = None;
            let mut emitted = Vec::new();
            partial(&old, &view, covered, &mut |start, style, text, _| {
                if text.is_empty() {
                    emitted.push(start);
                }
                for i in 0..text.len().max(1) {
                    let p = Position::new(start.x + i as u16, start.y);
                    assert!(!covered.contains(p));
                    let mut cell = *style;
                    if let Some(&ch) = text.get(i) {
                        assert!(matches!(ch, b' '..=b'~'));
                        cell.symbol = char::from(ch);
                    }
                    assert_eq!(view.get(p), Some(&cell));
                    *patched.get_mut(p).unwrap() = cell;
                    cursor = Some(p);
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(view.cells(), patched.cells());
            assert_eq!(last_change, cursor);
            assert_eq!(special, emitted);
        }
        let mut view = old.clone();
        *view.get_mut(Position::new(41, 47)).unwrap() = Cell::new('x');
        let err = partial(&old, &view, Rect::new(43, 47, 2, 1), &mut |_, _, _, _| {
            Err(io::Error::other("test write"))
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Other);
    }

    #[test]
    fn repeated_rules_respect_utf8_width_style_unchanged_cells_and_batch_edges() {
        let area = Rect::new(9, 4, (TEXT * 2) as u16, 3);
        let mut old = Buffer::filled(area, Cell::new('.'));
        let mut next = Buffer::filled(area, Cell::new('─'));
        for (y, glyph) in [(4, '─'), (5, '═'), (6, '█')] {
            next.row_slice_mut(y, area.x..area.right())
                .fill(Cell::new(glyph));
            *old.get_mut(Position::new(30, y)).unwrap() = Cell::new(glyph);
            next.get_mut(Position::new(37, y)).unwrap().bg = Color::Blue;
            for (i, symbol) in ['A', '界', '界', '⣿', '│', 'b'].into_iter().enumerate() {
                next.get_mut(Position::new(44 + i as u16, y))
                    .unwrap()
                    .symbol = symbol;
            }
        }
        let mut out = old.clone();
        let mut chunks = 0;
        let mut last = None;
        full(&old, &next, &mut |pos, cell, text, offset| {
            let mut single = [0; 4];
            let spelling = if text.is_empty() {
                cell.symbol.encode_utf8(&mut single)
            } else {
                std::str::from_utf8(text).unwrap()
            };
            assert_eq!(spelling.chars().count(), usize::from(offset) + 1);
            if !text.is_ascii() {
                assert!(spelling.chars().all(|c| c == cell.symbol));
                assert!(matches!(cell.symbol, '─' | '═' | '█'));
                assert!(text.len() <= TEXT);
                if text.len() == TEXT / 3 * 3 {
                    chunks += 1;
                }
            }
            for (i, symbol) in spelling.chars().enumerate() {
                let p = Position::new(pos.x + i as u16, pos.y);
                let value = Cell { symbol, ..*cell };
                assert_eq!(Some(&value), next.get(p));
                assert_ne!(Some(&value), out.get(p));
                *out.get_mut(p).unwrap() = value;
                last = Some(p);
            }
            Ok(())
        })
        .unwrap();
        assert!(chunks >= 3);
        assert_eq!(
            last,
            Some(Position::new(area.right() - 1, area.bottom() - 1))
        );
        assert_eq!(out.cells(), next.cells());
    }

    #[test]
    fn rule_followed_by_adjacent_and_distant_text_has_identical_wire_cursor_moves() {
        let area = Rect::new(0, 0, 160, 4);
        let prev = Buffer::empty(area);
        let mut next = prev.clone();
        for (y, symbol) in [(1, '─'), (2, '█')] {
            next.row_slice_mut(y, 2..123).fill(Cell::new(symbol));
            next.get_mut(Position::new(123, y)).unwrap().symbol = 'a';
            next.get_mut(Position::new(133, y)).unwrap().symbol = 'z';
        }
        for repeat in [true, false] {
            let backend = || {
                CrosstermBackend::new(Vec::new())
                    .with_scroll_regions(true)
                    .with_repeat_chars(repeat)
            };
            let mut grouped = backend();
            let mut scalar = backend();
            grouped.draw_diff(&prev, &next).unwrap();
            scalar.draw(next.diff_iter(&prev)).unwrap();
            assert_eq!(grouped.writer(), scalar.writer());
        }
    }

    fn apply_scan<'a>(
        surface: &mut Buffer,
        next: &Buffer,
        expected_last: Option<Position>,
        spans: impl Iterator<Item = Row<'a>>,
    ) {
        let mut writes = 0;
        let mut last = None;
        scan(spans, &mut |pos, cell, text, offset| {
            let mut symbol = [0; 4];
            let value = if text.is_empty() {
                cell.symbol.encode_utf8(&mut symbol)
            } else {
                std::str::from_utf8(text).unwrap()
            };
            assert_eq!(value.chars().count(), usize::from(offset) + 1);
            for (i, ch) in value.chars().enumerate() {
                let p = Position::new(pos.x + i as u16, pos.y);
                let value = Cell {
                    symbol: ch,
                    ..*cell
                };
                assert_eq!(next.get(p), Some(&value));
                *surface.get_mut(p).unwrap() = value;
                last = Some(p);
                writes += 1;
            }
            Ok(())
        })
        .unwrap();
        assert!(writes > 0);
        assert_eq!(surface.cells(), next.cells());
        assert_eq!(last, expected_last);
    }

    #[test]
    fn blank_runs_stop_at_styles_gaps_and_scratch_boundaries() {
        let fill = Cell {
            bg: Color::Rgb(11, 12, 13),
            ..Cell::EMPTY
        };
        for width in [
            11,
            12,
            13,
            400,
            TEXT as u16,
            TEXT as u16 + 1,
            TEXT as u16 * 2 + 25,
        ] {
            let area = Rect::new(7, 2, width, 3);
            let mut prior = Buffer::empty(area);
            let mut next = Buffer::empty(area);
            for y in area.y..area.bottom() {
                let row = area.x..area.right();
                let old = prior.row_slice_mut(y, row.clone());
                let new = next.row_slice_mut(y, row);
                new.fill(fill);
                // Differ in only one channel at a time. An unchanged
                // suffix must not move the final cursor.
                old.fill(Cell {
                    bg: match y {
                        2 => Color::Rgb(0, 12, 13),
                        3 => Color::Rgb(11, 0, 13),
                        _ => Color::Rgb(11, 12, 0),
                    },
                    ..Cell::EMPTY
                });
                if width >= 108 {
                    new[9].fg = Color::Black;
                    new[20].symbol = 'x';
                    new[33].modifier = Modifier::BOLD;
                    old[48..52].fill(fill);
                    old[68..76].fill(fill);
                    old[90] = Cell {
                        symbol: '?',
                        ..fill
                    };
                    new[107].bg = Color::Rgb(12, 11, 13);
                }
                old[usize::from(width) - 4..].fill(fill);
            }
            for exposed in [false, true] {
                let mut actual = if exposed {
                    Buffer::empty(area)
                } else {
                    prior.clone()
                };
                let end = area.right() - if exposed { 1 } else { 5 };
                let rows = (area.y..area.bottom()).map(|y| Row {
                    pos: Position::new(area.x, y),
                    current: next.row_slice(y, area.x..area.right()),
                    prior: prior.row_slice(y, area.x..area.right()),
                    exposed,
                });
                apply_scan(
                    &mut actual,
                    &next,
                    Some(Position::new(end, area.bottom() - 1)),
                    rows,
                );
            }
        }
    }

    #[test]
    fn shifted_rows_preserve_whole_exposed_runs_and_adjacent_styles() {
        use crate::scroll::Scroll;
        // Too wide for the stack scratch. The blank stripe must be fully
        // repainted even where the old image was also blank.
        let area = Rect::new(0, 0, TEXT as u16 + 119, 18);
        let mut before = Buffer::empty(area);
        for y in 0..area.height {
            before.row_slice_mut(y, 0..area.width).fill(Cell {
                fg: Color::Rgb(45, y as u8, 120),
                ..Cell::new(char::from(b'a' + y as u8))
            });
        }
        for up in [true, false] {
            let mut before = before.clone();
            let src = Rect::new(0, if up { 1 } else { 0 }, area.width, area.height - 1);
            let dst = Position::new(0, if up { 0 } else { 1 });
            let edge = if up { area.height - 1 } else { 0 };
            before.row_slice_mut(edge, 0..145).fill(Cell::EMPTY);
            before.row_slice_mut(edge, 145..698).fill(Cell::new('─'));
            before.get_mut(Position::new(366, edge)).unwrap().bg = Color::Magenta;
            let mut next = before.clone();
            next.blit(&before, src, dst);
            next.row_slice_mut(edge, 698..area.width).fill(Cell::EMPTY);
            let p = Position::new(717, 9);
            next.get_mut(p).unwrap().modifier = Modifier::BOLD;
            next.get_mut(Position::new(1435, 10)).unwrap().symbol = '界';
            let scroll = Scroll::detect(&before, &next).unwrap();
            let mut actual = before.clone();
            actual.blit(&before, src, dst);
            actual
                .row_slice_mut(edge, 0..area.width)
                .fill(Cell::new('?'));
            let last = scroll.changes(&before, &next).last().map(|(p, _)| p);
            apply_scan(&mut actual, &next, last, scroll.rows(&before, &next));
        }
    }

    #[test]
    fn shifted_panes_repaint_their_edge_with_retained_regions_on_either_side() {
        use crate::scroll_pane::Pane;
        use rstui_core::{Line, RowCache, Style};
        use std::rc::Rc;
        let width = 80;
        let lines: Rc<[Line<'static>]> = (0..80)
            .map(|n| {
                Line::from(format!("{n}  ─────────  abc")).style(Style::new().fg(Color::Indexed(n)))
            })
            .collect();
        let page = Rect::new(18, 2, 40, 24);
        let cache = RowCache::default();
        let draw = |offset| {
            let mut frame = Buffer::filled(Rect::new(0, 0, width, 32), Cell::new('.'));
            assert!(cache.paint(&lines, offset, page, &mut frame, Cell::EMPTY));
            frame
        };
        let before = draw(15);
        for distance in [1, 4] {
            for up in [false, true] {
                let mut next = draw(if up { 15 + distance } else { 15 - distance });
                let pane = Pane::detect(&before, &next).unwrap();
                let d = distance as u16;
                let exposed = Rect::new(
                    page.x,
                    if up { page.bottom() - d } else { page.y },
                    page.width,
                    d,
                );
                next.get_mut(Position::new(7, 7)).unwrap().bg = Color::Red;
                next.get_mut(Position::new(68, 5)).unwrap().symbol = '!';
                // Retained bands left and right, spanning the edge, or
                // entirely inside the edge. An exposed region always wins.
                for pinned in [
                    Rect::ZERO,
                    Rect::new(8, 1, 10, 27),
                    Rect::new(58, 1, 7, 27),
                    Rect::new(8, exposed.y, 52, d),
                    Rect::new(19, exposed.y, 8, d),
                ] {
                    let mut surface = before.clone();
                    surface.blit(
                        &before,
                        Rect::new(
                            page.x,
                            if up { page.y + d } else { page.y },
                            page.width,
                            page.height - d,
                        ),
                        Position::new(page.x, if up { page.y } else { page.y + d }),
                    );
                    surface.fill_region(exposed, Cell::new('?'));
                    let last = pane.changes(&before, &next, pinned).last().map(|(p, _)| p);
                    apply_scan(&mut surface, &next, last, pane.rows(&before, &next, pinned));
                }
            }
        }
    }

    #[test]
    fn repeated_rgb_columns_need_less_output() {
        if crossterm::style::Colored::ansi_color_disabled_memoized() {
            return;
        }
        let cells = data(TEXT * 2);
        let encode = |compact| {
            let mut backend = CrosstermBackend::new(Vec::new()).with_scroll_regions(compact);
            backend.draw(cells.iter().map(|(p, c)| (*p, c))).unwrap();
            backend.writer().len()
        };
        let ordinary = encode(false);
        let compact = encode(true);
        assert!(compact < ordinary, "{compact} >= {ordinary}");
    }
}
