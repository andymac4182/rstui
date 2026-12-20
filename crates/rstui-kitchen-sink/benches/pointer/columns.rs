//! Isolate the state change on a header drop, without rasterization.
use super::{CYCLES, HeapCounters, Instant, checkpoint};
use rstui_widgets::{DataColumn, DataRow, DataTableState, SortDirection};
use std::hint::black_box;

pub(super) fn measure(physical: bool, counters: bool) {
    const ROWS: usize = 100_000;
    let mut rows = (0..ROWS)
        .map(|_| DataRow::text(["design", "alice", "blue", "ready", "123", "true"]))
        .collect::<Vec<_>>();
    let mut columns = ["Room", "Owner", "Color", "State", "ID", "Flag"].map(DataColumn::new);
    let mut state = DataTableState::new();
    state.set_sort_keys([
        (0, SortDirection::Ascending),
        (4, SortDirection::Descending),
    ]);
    state.set_group_by(Some(2));
    state.begin_edit(ROWS - 1, 0);
    let mut samples = [0u64; CYCLES];
    if counters {
        checkpoint("start");
    }
    let before = HeapCounters::read();
    let started = Instant::now();
    for (i, sample) in samples.iter_mut().enumerate() {
        let (from, to) = if i % 2 == 0 { (0, 5) } else { (5, 0) };
        let start = Instant::now();
        if physical {
            if from == 0 {
                columns.rotate_left(1);
            } else {
                columns.rotate_right(1);
            }
            for row in &mut rows {
                row.move_cell(from, to);
            }
            state.reorder_column(from, to);
        } else {
            assert!(state.move_column(&mut columns, from, to));
        }
        black_box((&columns, &rows, &state));
        *sample = start.elapsed().as_nanos() as u64;
        let cell = black_box(&columns)[to].cell_index(to);
        let row = &black_box(&rows)[i * 97 % ROWS];
        assert_eq!(row.cell_text(cell).as_deref(), Some("design"));
        assert_eq!(state.editing(), Some((ROWS - 1, to)));
        assert_eq!(state.sort(), Some((to, SortDirection::Ascending)));
        assert_eq!(
            state.sort_keys()[1],
            (if to == 5 { 3 } else { 4 }, SortDirection::Descending)
        );
        assert_eq!(state.grouped_by(), Some(if to == 5 { 1 } else { 2 }));
    }
    let elapsed = started.elapsed();
    let heap = HeapCounters::read().delta(&before);
    if counters {
        checkpoint("finish");
    }
    assert!(heap.is_zero(), "{heap:?}");
    samples.sort_unstable();
    let p99 = samples[CYCLES * 99 / 100 - 1];
    let method = if physical {
        "move cells"
    } else {
        "move headers"
    };
    println!(
        "{CYCLES} transfers in {elapsed:?}, {method}, {ROWS} rows, zero heap calls, p50 {} ns, p99 {p99} ns",
        samples[CYCLES / 2]
    );
    if !physical && std::env::var_os("RSTUI_CHECK_FRAMES").is_some() {
        assert!(p99 <= 1_000_000 && elapsed.as_micros() < CYCLES as u128 * 1_000);
    }
}
