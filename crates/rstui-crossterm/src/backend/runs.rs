//! Coalesce adjacent ASCII cells of one style. On dense RGB tables and
//! split views a few styles can alternate hundreds of times per frame.
//! Within a synchronized update we can visit disjoint runs by style.
//! Keep both ends in place for cursor parity. No state survives a draw.

use super::{Buffer, Cell, Color, Position, io};

const LIMIT: usize = 192;
const TEXT: usize = 2048;
const PALETTE: usize = 12;

#[derive(Clone, Copy)]
struct Run<'a> {
    cell: &'a Cell,
    pos: Position,
    offset: u16,
    next: u16,
}

#[derive(Clone, Copy, Default)]
struct Chain {
    head: u16,
    tail: u16,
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

type Emit<'a> = dyn FnMut(Position, &Cell, &[u8]) -> io::Result<()> + 'a;

fn flush(runs: &mut [Run<'_>], text: &[u8], sorted: bool, emit: &mut Emit<'_>) -> io::Result<()> {
    let linked = sorted && link(runs);
    let mut index = 0;
    while let Some(run) = runs.get(index) {
        let start = usize::from(run.offset);
        let end = runs
            .get(index + 1)
            .map_or(text.len(), |r| usize::from(r.offset));
        emit(run.pos, run.cell, &text[start..end])?;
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
    let mut runs = [Run {
        cell: &Cell::EMPTY,
        pos: Position::new(0, 0),
        offset: 0,
        next: 0,
    }; LIMIT];
    let mut text = [0; TEXT];
    let (mut n, mut bytes) = (0, 0);
    let mut sorted = true;
    let mut last = Position::new(0, 0);
    let mut previous = &Cell::EMPTY;
    for (pos, cell) in cells {
        if !matches!(cell.symbol, ' '..='~') {
            // Never move a run across Unicode or a control character.
            flush(&mut runs[..n], &text[..bytes], false, emit)?;
            emit(pos, cell, &[])?;
            (n, bytes, sorted) = (0, 0, true);
            continue;
        }
        if n == LIMIT || bytes == TEXT {
            flush(&mut runs[..n], &text[..bytes], sorted, emit)?;
            (n, bytes, sorted) = (0, 0, true);
        }
        let mut join = false;
        if n != 0 && pos.y == last.y && pos.x > last.x && same_style(previous, cell) {
            let gap = usize::from(pos.x - last.x - 1);
            join = gap == 0;
            if (1..=4).contains(&gap) && bytes + gap < TEXT {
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
        text[bytes] = cell.symbol as u8;
        bytes += 1;
    }
    flush(&mut runs[..n], &text[..bytes], sorted, emit)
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
            &mut |pos, cell, text| {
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
        for ch in ['\n', '\x1b', '\u{301}', '界', 'é', '\u{7f}'] {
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
        use rstui_core::Rect;
        let encode = |surface: Option<&Buffer>, distance: u16| {
            let from = Position::new(11, 7);
            let to = Position::new(11 + distance, 7);
            let a = Cell::new('a');
            let b = Cell::new('b');
            let mut output = Vec::new();
            clustered([(from, &a), (to, &b)], surface, &mut |position, _, text| {
                output.push((position.x, text.to_vec()));
                Ok(())
            })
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
