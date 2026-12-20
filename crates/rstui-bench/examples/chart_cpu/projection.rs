//! Project and draw the same 10,000 records on every input.
use rstui_core::{Buffer, Rect, Widget};
use rstui_widgets::{
    DataColumn, DataProjection, DataRow, DataTable, DataTableState, ProjectionCache,
    SortDirection::{Ascending, Descending},
};
use std::{hint::black_box, time::Instant};

pub(super) fn run(kind: &str, area: Rect) {
    let columns = ["Queue", "Name", "Attempts", "State"].map(DataColumn::new);
    let rows: Vec<_> = (0..10_000)
        .map(|i| {
            let k = (i * 4099) % 10_000;
            DataRow::text([
                format!("queue {:02}", k % 64),
                format!("Run #{k:05}"),
                (k % 17).to_string(),
                ["Completed", "Pending", "Cancelled"][k % 3].to_owned(),
            ])
        })
        .collect();
    let mut buf = Buffer::empty(area);
    let mut projection = DataProjection::default();
    let cache = if kind == "indexed" {
        ProjectionCache::indexed()
    } else {
        ProjectionCache::new()
    };
    let mut state = DataTableState::new();
    state.set_group_by(matches!(kind, "group" | "cache" | "regroup").then_some(0));
    if kind == "cache" {
        state.set_sort(Some((1, Ascending)));
        state.set_filter("pend");
        state.toggle_collapse("queue 25");
    }
    let mut draw = |i: usize| {
        let even = i % 2 == 0;
        match kind {
            "filter" | "indexed" => state.replace_filter(if even { "pend" } else { "run #00" }),
            "sort" | "reverse" => state.set_sort_keys([
                (2, Ascending),
                (1, if even { Ascending } else { Descending }),
            ]),
            "group" | "regroup" => state.toggle_group_direction(),
            "cache" => {}
            _ => panic!("unknown projection case: {kind}"),
        }
        buf.reset();
        let mut render = |visual: &[rstui_widgets::VisualRow]| {
            black_box(DataTable::new(&columns, &rows, visual, &state)).render(area, &mut buf);
            black_box(&buf);
        };
        if matches!(kind, "cache" | "reverse" | "regroup" | "indexed") {
            cache.with_rows(&columns, &rows, &state, render);
        } else {
            projection.rebuild(&columns, &rows, &state);
            render(projection.rows());
        }
    };
    for i in 0..8 {
        draw(i);
    }
    super::checkpoint("start");
    let start = Instant::now();
    for i in 0..1000 {
        draw(i);
    }
    let elapsed = start.elapsed();
    super::checkpoint("finish");
    println!("1000 frames in {elapsed:?}");
}
