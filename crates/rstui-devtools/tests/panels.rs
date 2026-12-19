//! Isolate the process-wide allocator from other tests. To check mean and
//! p99 as well as allocations, set RSTUI_CHECK_FRAMES=1 in a release build.

use rstui_core::{Rect, Terminal, TestBackend};
use rstui_devtools::{
    Inspector, InspectorPanel, InspectorState,
    alloc::{CountingAllocator, snapshot},
    panels::{FormPanel, TablePanel, ViewportPanel},
};
use rstui_widgets::{CellSource, CellValue, Column, FormState, Pin, TableModel, VirtualTable};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator::system();

struct Orders;

impl CellSource for Orders {
    fn row_count(&self) -> usize {
        1_000_000
    }
    fn cell(&self, _: usize, _: u64) -> CellValue<'_> {
        panic!("no cell reads during inspection")
    }
}

const AREA: Rect = Rect::new(0, 0, 400, 120);

fn measure(name: &str, mut draw: impl FnMut(usize)) {
    let check = std::env::var_os("RSTUI_CHECK_FRAMES").is_some();
    let n = if cfg!(debug_assertions) && !check {
        10
    } else {
        1000
    };
    let mut times = Vec::with_capacity(n);
    draw(0);
    let start = snapshot();
    for i in 0..n {
        let t = Instant::now();
        draw(i);
        times.push(t.elapsed());
    }
    let d = snapshot().delta(&start);
    assert_eq!((d.allocs, d.bytes), (0, 0), "{name}");
    times.sort_unstable();
    let avg = times.iter().sum::<Duration>() / n as u32;
    let p99 = times[(n * 99).div_ceil(100) - 1];
    println!(
        "{name:>14}  0 allocations, {:.1} FPS, mean {avg:?}, p99 {p99:?}",
        1.0 / avg.as_secs_f64()
    );
    if check {
        assert!(
            avg < Duration::from_millis(1) && p99 <= Duration::from_millis(1),
            "{name}"
        );
    }
}

#[test]
fn active_panel_draws_without_allocations() {
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut form = FormState::new();
    for id in 0..10_000 {
        form.register(id, "Description");
        if id % 13 == 0 {
            form.validate(id, Err("Required".into()));
        }
    }
    let mut table = TableModel::new(
        &Orders,
        (0..10_000).map(|col| Column::new(col, "Value", 12)),
    )
    .unwrap();
    table.columns.pin(0, Pin::Start);
    table.columns.pin(9999, Pin::End);
    let mut nav = InspectorState::default();
    for (tab, name) in ["Viewports", "Table", "Form"].into_iter().enumerate() {
        nav.select_panel(tab);
        measure(name, |i| {
            let grid = VirtualTable::new(&Orders, &table)
                .offsets(800_000 + i, 50_000 + i)
                .pinned_rows(2, 1);
            grid.with_windows(AREA, |_, rows, cols| {
                let windows = [("Rows", rows), ("Columns", cols)];
                let panels: &[&dyn InspectorPanel] = &[
                    &ViewportPanel::new(&windows),
                    &TablePanel::new(&Orders, &table),
                    &FormPanel::new(&form).show_labels(true).show_errors(true),
                ];
                nav.select([i % 2, i % 5, 7_000 + i % 3_000][tab] as u64);
                terminal
                    .draw(|f| f.render_widget(Inspector::new(panels, &nav), AREA))
                    .unwrap();
            });
        });
    }

    #[cfg(feature = "cache-stats")]
    {
        use rstui_widgets::{Markdown, RenderCache};
        RenderCache::new().scope(|| {
            nav.select_panel(0);
            measure("Cache", |i| {
                let _ = Markdown::new("**Hello**").line_count(24);
                let stats = RenderCache::current_stats().unwrap();
                assert_eq!(stats.markdown.misses, 1);
                nav.select((i % 3) as u64);
                terminal
                    .draw(|f| f.render_widget(Inspector::new(&[&stats], &nav), AREA))
                    .unwrap();
            });
        });
    }
}
