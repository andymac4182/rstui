//! Repaint sparse updates in a full 400x120 dashboard under a moving
//! pointer. Keep the allocation counter isolated from sibling tests.

use rstui::core::{Buffer, Color, Position, Rect, Style, Terminal, TestBackend, WidgetCache};
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use std::time::{Duration, Instant};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::system();

const AREA: Rect = Rect::new(0, 0, 400, 120);
const COUNT: usize = if cfg!(debug_assertions) { 36 } else { 1600 };
type Rows = [u16; 120];

fn paint(buf: &mut Buffer, old: Option<&Rows>, rows: &Rows) {
    for (i, &value) in rows.iter().enumerate() {
        if old.is_some_and(|previous| previous[i] == value) {
            continue;
        }
        let row = Rect::new(0, i as u16, 400, 1);
        let style = Style::new()
            .fg(Color::Cyan)
            .bg(Color::Indexed((i % 8) as u8));
        buf.clear_region(row);
        buf.paint_region(row, ' ', style);
        let title = if value % 2 == 0 {
            "In progress"
        } else {
            "Done"
        };
        buf.set_str(row.position(), title, style);
        let n = rstui::core::format_inline!("Row {i}  Revision {value}");
        buf.set_str(Position::new(376, row.y), n.as_str(), style);
    }
}

fn preview(buf: &mut Buffer, i: usize) {
    let at = Position::new((i * 37 % 375) as u16, (i * 31 % 120) as u16);
    buf.set_str(at, "Moving appointment", Style::new().fg(Color::Magenta));
}

fn main() {
    for incremental in [false, true] {
        let mut term = Terminal::new(TestBackend::new(400, 120)).unwrap();
        let cache = WidgetCache::new();
        let mut rows: Rows = [0; 120];
        let mut times = Vec::with_capacity(COUNT);
        let mut expected = Buffer::empty(AREA);
        for i in 0..=COUNT {
            let index = i * 103 % rows.len();
            rows[index] += 1;
            if i % 8 == 0 {
                rows[(index + 13) % 120] += 1;
            }
            let before = HeapCounters::read();
            let start = Instant::now();
            term.draw(|frame| {
                if incremental {
                    cache.render_incremental(rows, AREA, frame, |old, layer| {
                        paint(layer.buffer_mut(), old, &rows);
                    });
                } else {
                    cache.render_frame(rows, AREA, frame, |layer| {
                        paint(layer.buffer_mut(), None, &rows);
                    });
                }
                preview(frame.buffer_mut(), i);
            })
            .unwrap();
            let elapsed = start.elapsed();
            if i != 0 {
                assert_eq!(HeapCounters::read().delta(&before), HeapCounters::default());
                times.push(elapsed);
            }
            paint(&mut expected, None, &rows);
            preview(&mut expected, i);
            assert_eq!(term.backend().buffer(), &expected, "visible frame {i}");
        }
        let mean = times.iter().sum::<Duration>() / COUNT as u32;
        times.sort_unstable();
        let p99 = times[(99 * COUNT).div_ceil(100) - 1];
        let mode = if incremental { "incremental" } else { "full" };
        eprintln!("{mode} 400x120 mean {mean:?}, p99 {p99:?}, zero heap calls");
        if incremental && std::env::var_os("RSTUI_CHECK_FRAMES").is_some() {
            assert!(mean < Duration::from_millis(1) && p99 <= Duration::from_millis(1));
        }
    }
}
