mod ranges;
use super::*;
use std::{cell::Cell, num::NonZeroUsize};

struct Source {
    count: usize,
    calls: Cell<usize>,
    rev: Cell<u64>,
}
impl Source {
    fn new(count: usize) -> Self {
        Self {
            count,
            calls: Cell::new(0),
            rev: Cell::new(0),
        }
    }
}
impl CellSource for Source {
    fn row_count(&self) -> usize {
        self.count
    }
    fn revision(&self) -> u64 {
        self.rev.get()
    }
    fn row_id(&self, i: usize) -> u64 {
        900 + i as u64
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        assert!(row < self.count);
        self.calls.set(self.calls.get() + 1);
        match column {
            5 => CellValue::Text(["rust", "tui", "Rustaceans", "rust", "new"][row % 5]),
            10 => [
                CellValue::Integer(10),
                CellValue::Integer(2),
                CellValue::Integer(2),
                CellValue::Integer(11),
                CellValue::Empty,
            ][row % 5],
            15 => CellValue::Date(row as i64, "today"),
            _ => CellValue::Boolean(row % 2 == 1),
        }
    }
}
fn table(src: &Source) -> TableModel {
    TableModel::new(
        src,
        [
            Column::new(5, "Room", 5).limits(3, 7),
            Column::new(10, "Count", 5),
            Column::new(15, "Date", 5),
        ],
    )
    .unwrap()
}

#[test]
fn sort_filter_facets_and_revisions() {
    use SortDirection::*;
    let src = Source::new(5);
    let mut model = table(&src);
    let query = TableQuery {
        sort: &[SortKey::new(10, Ascending), SortKey::new(15, Descending)],
        ..Default::default()
    };
    model.project(&src, query);
    let order = |m: &TableModel| {
        (0..m.len())
            .map(|i| m.source_row(i).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&model), [2, 1, 0, 3, 4]);
    model.project(
        &src,
        TableQuery {
            sort: &[SortKey::new(10, Descending)],
            ..Default::default()
        },
    );
    assert_eq!(order(&model), [3, 0, 1, 2, 4]);
    let filtered = TableQuery {
        search: "RUST",
        filters: &[(
            10,
            Predicate::Between(CellValue::Integer(5), CellValue::Integer(12)),
        )],
        ..query
    };
    model.project(&src, filtered);
    assert_eq!(order(&model), [0, 3]);
    let facets = Facets::new(&src, 10, model.columns.visible_ids(), filtered);
    assert_eq!(facets.min, Some(CellValue::Integer(2)));
    assert_eq!(facets.max, Some(CellValue::Integer(11)));
    assert_eq!(facets.counts["10"], 1);
    assert_eq!(Facets::new(&src, 10, &[], TableQuery::default()).missing, 1);
    src.rev.set(3);
    assert!(!model.current(&src));
    let area = Rect::new(0, 0, 20, 20);
    let before = src.calls.get();
    let view = VirtualTable::new(&src, &model);
    assert_eq!(view.hit(area, Position::new(2, 1)), None);
    view.render(area, &mut Buffer::empty(area));
    assert_eq!(src.calls.get(), before);
}

#[test]
fn selection_tracks_ids_across_sort_reorder_visibility_and_pins() {
    let src = Source::new(5);
    let mut m = table(&src);
    assert!(m.select(&src, 0, 0, false));
    assert!(m.step(&src, 2, 1, true));
    assert!(m.toggle_row(902));
    let selection = m.selection().unwrap();
    m.project(
        &src,
        TableQuery {
            sort: &[SortKey::new(10, SortDirection::Ascending)],
            ..Default::default()
        },
    );
    assert_eq!(m.selection(), Some(selection));
    assert_eq!(m.bounds(), Some((1..=2, 0..=1)));
    let mut text = String::new();
    assert_eq!(m.write_tsv(&src, &mut text).unwrap(), 4);
    assert_eq!(text, "Rustaceans\t2\nrust\t10");
    assert!(m.columns.show(10, false));
    assert!(m.bounds().is_none());
    assert!(m.columns.show(10, true));
    assert!(m.columns.move_to(15, 1));
    assert!(m.columns.pin(10, Pin::Start));
    assert_eq!(m.columns.visible_ids(), [10, 5, 15]);
    assert_eq!(m.bounds(), Some((1..=2, 0..=1)));
    assert!(m.columns.fit(5, &src, 0..5));
    assert_eq!(m.columns.at(1).unwrap().width(), 7);
    assert!(m.columns.nudge(5, -10));
    assert_eq!(m.columns.at(1).unwrap().width(), 3);
    assert!(m.columns.reset_width(5));
    assert!(m.selected_rows().contains(&902));
    assert_eq!(m.active(), Some((1, 0)));
    assert!(Columns::new([Column::new(1, "x", 2), Column::new(1, "y", 3)]).is_err());
}

#[test]
fn grips_match_resize_targets_even_for_clipped_and_right_pinned_columns() {
    let src = Source::new(16);
    let mut model = TableModel::new(&src, (0..10).map(|id| Column::new(id, "x", 4))).unwrap();
    for id in [8, 9] {
        model.columns.pin(id, Pin::End);
    }
    let area = Rect::new(7, 4, 22, 2);
    let start = Position::new(area.right() - 5, area.y);
    let end = Position::new(start.x - 2, area.y);
    let (id, drag) = VirtualTable::new(&src, &model)
        .column_resize_at(area, start)
        .unwrap();
    assert_eq!(id, 9);
    assert_eq!(drag.size_at(end), 6);
    assert!(model.columns.resize(id, drag.size_at(end)));
    let table = VirtualTable::new(&src, &model).resize_handles(Style::new().fg(Color::Blue));
    assert_eq!(table.hit(area, end), Some(TableHit::Resize(id)));
    for width in [8, 22, 64] {
        let area = Rect::new(7, 4, width, 2);
        for offset in [0, 1, 4, 11, 500] {
            let table = table.offsets(0, offset);
            for x in area.x..area.right() {
                let pos = Position::new(x, area.y);
                let mut buf = Buffer::empty(Rect::new(x, area.y, 1, 1));
                table.render(area, &mut buf);
                let cell = buf.get(pos).unwrap();
                assert_eq!(
                    cell.symbol == '│',
                    table.column_resize_at(area, pos).is_some(),
                    "{width} {offset} {x}"
                );
            }
        }
    }
    // With space to spare, a pinned column keeps its natural position.
    let wide = Rect::new(7, 4, 64, 2);
    let (id, drag) = table
        .column_resize_at(wide, Position::new(wide.x + 44, wide.y))
        .unwrap();
    assert_eq!(id, 8);
    assert_eq!(drag.size_at(Position::new(wide.x + 46, wide.y)), 6);
}

#[test]
fn resizing_a_scrolled_column_tracks_its_id_and_schema_limits() {
    let src = Source::new(16);
    let mut model = TableModel::new(
        &src,
        (0..10_000).map(|id| Column::new(id, "x", 4).limits(2, 20)),
    )
    .unwrap();
    model.columns.pin(0, Pin::Start);
    model.columns.show(1, false);
    let area = Rect::new(11, 23, 24, 7);
    let table = VirtualTable::new(&src, &model).offsets(0, 15000);
    assert!(
        table
            .column_resize_at(area, Position::new(16, 23))
            .is_none()
    );
    let (id, drag) = table.column_resize_at(area, Position::new(20, 23)).unwrap();
    assert_eq!(id, 3002);
    assert_eq!(drag.size_at(Position::new(0, 23)), 2);
    assert_eq!(drag.size_at(Position::new(u16::MAX, 23)), 20);
    assert!(
        model
            .columns
            .resize(id, drag.size_at(Position::new(23, 23)))
    );
    assert_eq!(model.columns.at(3001).unwrap().width(), 7);
    let table = VirtualTable::new(&src, &model).offsets(0, 15000);
    assert_eq!(
        table.hit(area, Position::new(23, 23)),
        Some(TableHit::Resize(id))
    );
    assert_eq!(src.calls.get(), 0);
}

#[test]
fn only_visible_cells_of_wide_million_row_table_are_borrowed() {
    let src = Source::new(1_000_000);
    let mut model = TableModel::new(&src, (0..10_000).map(|id| Column::new(id, "x", 4))).unwrap();
    model.columns.pin(0, Pin::Start);
    model.columns.pin(9999, Pin::End);
    assert!(model.order_is_implicit());
    let area = Rect::new(11, 23, 24, 7);
    let v = crate::DataTable::virtualized(&src, &model)
        .pinned_rows(1, 1)
        .offsets(800_000, 15_000);
    v.render(area, &mut Buffer::empty(area));
    assert_eq!(src.calls.get(), 30);
    assert_eq!(
        v.hit(area, Position::new(11, 23)),
        Some(TableHit::Header(0))
    );
    assert_eq!(
        v.hit(area, Position::new(15, 23)),
        Some(TableHit::Resize(0))
    );
    assert_eq!(
        v.hit(area, Position::new(11, 24)),
        Some(TableHit::Cell(CellKey::new(900, 0)))
    );
    assert_eq!(
        v.hit(area, Position::new(16, 25)),
        Some(TableHit::Cell(CellKey::new(800_901, 3001)))
    );
    assert_eq!(
        v.hit(area, Position::new(34, 29)),
        Some(TableHit::Cell(CellKey::new(1_000_899, 9999)))
    );
    let clip = Rect::new(17, 26, 1, 1);
    v.render(area, &mut Buffer::empty(clip));
    assert_eq!(src.calls.get(), 31);
}

#[test]
fn reveal_across_edges_and_local_or_remote_pages() {
    let src = Source::new(40);
    let mut m = table(&src);
    m.columns.pin(5, Pin::Start);
    m.select(&src, 27, 2, false);
    let area = Rect::new(0, 0, 11, 6);
    let (r, c) = VirtualTable::new(&src, &m)
        .pinned_rows(1, 1)
        .reveal(area)
        .unwrap();
    let view = VirtualTable::new(&src, &m).pinned_rows(1, 1).offsets(r, c);
    assert_eq!(
        view.hit(area, Position::new(10, 4)),
        Some(TableHit::Cell(CellKey::new(927, 15)))
    );
    let mut page = PageState::new(NonZeroUsize::new(9).unwrap(), Some(40));
    assert_eq!(page.pages(), Some(5));
    assert!(page.go_to(usize::MAX));
    assert_eq!(page.range(40), 36..40);
    assert!(!page.has_next());
    let v = VirtualTable::new(&src, &m).page(page);
    assert_eq!(
        v.hit(area, Position::new(2, 1)),
        Some(TableHit::Cell(CellKey::new(936, 5)))
    );
    v.with_windows(area, |start, rows, columns| {
        assert_eq!(start, 36);
        assert_eq!(rows.bands()[1].items, 0..4);
        assert_eq!(columns.bands()[0].items, 0..1);
        for y in 0..5 {
            for x in 0..11 {
                let expected = rows
                    .hit(y)
                    .zip(columns.hit(x))
                    .and_then(|(row, column)| m.cell_at(&src, start + row, column));
                assert_eq!(
                    v.hit(area, Position::new(x as u16, y as u16 + 1)),
                    expected.map(TableHit::Cell)
                );
            }
        }
    });

    assert_eq!(v.hit(area, Position::new(2, 5)), None);
    page.resize(NonZeroUsize::new(10).unwrap());
    assert_eq!(page.index(), 3);
    let mut remote = PageState::new(NonZeroUsize::new(30).unwrap(), None);
    assert!(!remote.advance());
    remote.received(None, true);
    assert!(remote.advance());
    assert_eq!(remote.offset(), 30);
    assert!(!remote.advance());
    assert!(remote.previous());
    assert!(remote.pagination().is_none());
}

#[test]
fn groups_keep_stable_ids_while_filtering_collapsing_and_paging() {
    let src = Source::new(20);
    let mut input = table(&src);
    let mut output = table(&src);
    let mut groups = TableGroups::default();
    let project = |groups: &mut TableGroups, input: &TableModel| {
        groups
            .project(
                &src,
                input,
                &[5, 15],
                &[(10, Aggregate::Sum), (22, Aggregate::Count)],
                |i, col| {
                    let room = [0, 1, 2, 0, 3][i % 5];
                    if col == 5 {
                        room
                    } else {
                        100 + 2 * room + (i % 2) as u64
                    }
                },
            )
            .unwrap()
    };
    project(&mut groups, &input);
    let rows = groups.view(&src);
    assert_eq!(rows.row_count(), 32);
    assert_eq!(rows.cell(0, 5), CellValue::Text("▾ rust (8)"));
    assert_eq!(rows.cell(0, 10), CellValue::Integer(84));
    assert_eq!(rows.cell(0, 22), CellValue::Integer(8));
    assert_eq!(rows.cell(1, 10), CellValue::Integer(42));
    assert_eq!(rows.cell(1, 22), CellValue::Integer(4));
    assert_eq!(rows.source_row(0), None);
    assert_eq!(rows.source_row(2), Some(0));
    assert_eq!(groups.header(100).unwrap().depth, 1);
    output.project(&rows, TableQuery::default());
    assert!(output.select(&rows, 2, 1, false));
    assert!(groups.toggle(100));
    assert!(!groups.toggle(900));
    assert!(!output.current(&groups.view(&src)));
    output.project(&groups.view(&src), TableQuery::default());
    assert_eq!(output.active(), None);
    assert!(groups.toggle(0));
    let rows = groups.view(&src);
    assert_eq!(rows.cell(0, 10), CellValue::Integer(84));
    assert_eq!(rows.row_count(), 22);
    assert_eq!(rows.row_index(100), None);
    assert_eq!(rows.row_index(900), None);
    assert!(groups.toggle(0));
    assert_eq!(groups.view(&src).row_count(), 28);
    assert_eq!(
        groups.view(&src).cell(1, 15),
        CellValue::Text("▸ today (4)")
    );
    input.project(
        &src,
        TableQuery {
            filters: &[(10, Predicate::Equal(CellValue::Integer(2)))],
            ..TableQuery::default()
        },
    );
    project(&mut groups, &input);
    assert!(groups.header(0).is_none());
    assert_eq!(groups.collapsed().collect::<Vec<_>>(), [100]);
    input.project(
        &src,
        TableQuery {
            sort: &[SortKey::new(10, SortDirection::Descending)],
            ..TableQuery::default()
        },
    );
    project(&mut groups, &input);
    assert_eq!(groups.view(&src).row_index(900), None);
    groups.set_collapsed([]);
    let rows = groups.view(&src);
    assert_eq!(rows.source_row(2), Some(3));
    output.project(&rows, TableQuery::default());
    assert_eq!(output.active(), Some((rows.row_index(900).unwrap(), 1)));
    let area = Rect::new(4, 8, 50, 10);
    let view = VirtualTable::new(&rows, &output).page(PageState::new(
        NonZeroUsize::new(2).unwrap(),
        Some(rows.row_count()),
    ));
    assert_eq!(
        view.hit(area, Position::new(4, 9)),
        Some(TableHit::Cell(CellKey::new(0, 5)))
    );
    assert_eq!(view.hit(area, Position::new(4, 11)), None);
    src.rev.set(4);
    assert_eq!(groups.view(&src).row_count(), 0);
    assert_eq!(groups.view(&src).cell(2, 10), CellValue::Empty);
    assert_eq!(
        groups.project(&src, &input, &[5], &[], |_, _| 0),
        Err(GroupError::Stale)
    );
}

#[test]
fn duplicate_group_keys_cannot_alias_leaves_or_different_parents() {
    let src = Source::new(10);
    let input = table(&src);
    let mut groups = TableGroups::default();
    groups.set_collapsed([900]);
    assert_eq!(
        groups.project(&src, &input, &[5], &[], |_, _| 900),
        Err(GroupError::Duplicate(900))
    );
    assert_eq!(groups.view(&src).row_count(), 0);
    assert!(groups.header(900).is_none());
    assert_eq!(
        groups.project(&src, &input, &[5, 10], &[], |i, c| if c == 5 {
            i as u64
        } else {
            42
        }),
        Err(GroupError::Duplicate(42))
    );
    assert!(!groups.toggle(42));
    groups
        .project(&src, &input, &[], &[], |_, _| unreachable!())
        .unwrap();
    assert_eq!(groups.view(&src).row_count(), 10);
}

#[test]
fn group_statistics_use_typed_values_and_skip_missing_cells() {
    struct Values;
    impl CellSource for Values {
        fn row_count(&self) -> usize {
            4
        }
        fn cell(&self, row: usize, col: u64) -> CellValue<'_> {
            use CellValue::*;
            match col {
                1 => Integer(i64::MAX),
                2 => [Empty, Number(3.5), Integer(1), Number(f64::NAN)][row],
                3 => [Text("z"), Text("ż"), Empty, Text("a")][row],
                4 => [Date(7, "old"), Date(15, "new"), Empty, Date(8, "next")][row],
                5 => Integer(2_300_000_000_000_001),
                _ => Empty,
            }
        }
    }
    let input = TableModel::new(&Values, []).unwrap();
    let mut groups = TableGroups::default();
    groups
        .project(
            &Values,
            &input,
            &[0],
            &[
                (1, Aggregate::Sum),
                (2, Aggregate::Mean),
                (3, Aggregate::Min),
                (4, Aggregate::Max),
                (5, Aggregate::Sum),
                (6, Aggregate::Sum),
            ],
            |_, _| 100,
        )
        .unwrap();
    let rows = groups.view(&Values);
    assert_eq!(rows.cell(0, 1), CellValue::Empty);
    assert_eq!(rows.cell(0, 2), CellValue::Number(2.25));
    assert_eq!(rows.cell(0, 3), CellValue::Text("a"));
    assert_eq!(rows.cell(0, 4), CellValue::Date(15, "new"));
    assert_eq!(rows.cell(0, 5), CellValue::Integer(9_200_000_000_000_004));
    assert_eq!(rows.cell(0, 6), CellValue::Empty);
}

mod editing;
mod filters;
mod spanning;
mod tree;

#[test]
fn sparse_remote_windows_are_not_paged_twice() {
    struct Window;
    impl CellSource for Window {
        fn row_count(&self) -> usize {
            3
        }
        fn row_id(&self, row: usize) -> u64 {
            [3_000, 9_301, 22_902][row]
        }
        fn cell(&self, row: usize, _: u64) -> CellValue<'_> {
            if row == 1 {
                CellValue::Empty
            } else {
                CellValue::Integer(self.row_id(row) as i64)
            }
        }
    }
    let mut cursor = PageState::new(NonZeroUsize::new(20).unwrap(), None);
    cursor.received(None, true);
    assert!(cursor.advance());
    assert!(!cursor.has_next());
    assert_eq!(cursor.pages(), None);
    let model = TableModel::new(&Window, [Column::new(1, "Event", 12)]).unwrap();
    let table = VirtualTable::new(&Window, &model);
    let area = Rect::new(1, 1, 15, 6);
    let mut buf = Buffer::empty(area);
    table.render(area, &mut buf);
    for y in 2..=4 {
        assert_eq!(
            table.hit(area, Position::new(3, y)),
            Some(TableHit::Cell(CellKey::new(
                Window.row_id(usize::from(y - 2)),
                1
            )))
        );
    }
    assert_eq!(buf.get(Position::new(1, 3)).unwrap().symbol, ' ');
    cursor.received(None, false);
    assert!(cursor.has_previous());
    assert!(cursor.previous());
    assert!(cursor.has_next());
}

#[test]
fn projected_columns_match_streaming_draws_with_pins_and_partial_clips() {
    struct Grid;
    impl CellSource for Grid {
        fn row_count(&self) -> usize {
            1_000_000
        }
        fn cell(&self, row: usize, col: u64) -> CellValue<'_> {
            match (row as u64 + col) % 6 {
                0 => CellValue::Empty,
                1 => CellValue::Integer(-((row as i64) * 31)),
                2 => CellValue::Text("∑ λ猫\ntext"),
                3 => CellValue::Number(-3.5),
                4 => CellValue::Boolean(row % 2 == 0),
                _ => CellValue::Date(3, "12 Aug"),
            }
        }
        fn style(&self, row: usize, col: u64) -> Style {
            match (row + col as usize) % 4 {
                0 => Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD),
                1 => Style::new()
                    .bg(Color::Red)
                    .remove_modifier(Modifier::ITALIC),
                _ => Style::new(),
            }
        }
    }
    for width in [1, 3, 10] {
        let mut table =
            TableModel::new(&Grid, (0..500).map(|id| Column::new(id, "value", width))).unwrap();
        table.columns.pin(0, Pin::Start);
        table.columns.pin(499, Pin::End);
        table.select(&Grid, 5301, 2, false);
        table.select(&Grid, 5309, 25, true);
        for size in [1, 12, 33, 400, 510, 516, 1100] {
            let area = Rect::new(7, 4, size, 16);
            for left in [0, 1, 10, 19, usize::MAX] {
                for crop in [
                    Rect::new(0, 0, size + 9, 23),
                    Rect::new(13, 8, size / 2, 9),
                    Rect::new(43, 11, 90, 11),
                ] {
                    let view = VirtualTable::new(&Grid, &table)
                        .offsets(5300, left)
                        .pinned_rows(1, 1)
                        .gutter(CheckState::Mixed);
                    let mut a = Buffer::empty(crop);
                    a.paint_region(crop, 'x', Style::new().add_modifier(Modifier::ITALIC));
                    let mut b = a.clone();
                    view.render(area, &mut a);
                    // Force general path. No source rows expose an outline.
                    view.tree_column(0).render(area, &mut b);
                    assert_eq!(
                        a.cells(),
                        b.cells(),
                        "size {size}, width {width}, left {left}, {crop:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn sorted_row_bounds_agree_with_inclusive_scans_in_both_directions() {
    use crate::SortDirection::{Ascending, Descending};
    use CellValue::{Date, Empty, Integer};
    struct Values(Vec<CellValue<'static>>);
    impl CellSource for Values {
        fn row_count(&self) -> usize {
            self.0.len()
        }
        fn cell(&self, i: usize, _: u64) -> CellValue<'_> {
            self.0[i]
        }
    }
    for direction in [Ascending, Descending] {
        for missing_last in [true, false] {
            let key = SortKey {
                column: 1,
                direction,
                missing_last,
            };
            let mut source = Values(
                (-5..=7)
                    .flat_map(|v| [Date(v, "a"), Date(v, "b"), Date(v, "c")])
                    .collect(),
            );
            if direction == Descending {
                source.0.reverse();
            }
            for _ in 0..4 {
                if missing_last {
                    source.0.push(Empty)
                } else {
                    source.0.insert(0, Empty)
                }
            }
            for lo in -8..=10 {
                for hi in -8..=10 {
                    let a = Date(lo, "lower");
                    let b = Date(hi, "upper");
                    let expected = (0..source.row_count())
                        .filter(|&i| Predicate::Between(a, b).accepts(source.0[i]))
                        .collect::<Vec<_>>();
                    assert_eq!(key.sorted_rows(&source, a, b).collect::<Vec<_>>(), expected);
                }
            }
            assert_eq!(key.sorted_rows(&source, Empty, Empty).len(), 4);
            assert!(key.sorted_rows(&source, Integer(0), Date(3, "")).is_empty());
            assert!(
                key.sorted_rows(&Values(vec![]), Integer(0), Integer(9))
                    .is_empty()
            );
        }
    }
}

#[test]
fn a_billion_row_interval_keeps_its_ids_and_touches_only_logarithmically_many_cells() {
    use crate::SortDirection::Ascending;
    struct Billion(Cell<usize>);
    impl CellSource for Billion {
        fn row_count(&self) -> usize {
            1_000_000_000
        }
        fn cell(&self, i: usize, column: u64) -> CellValue<'_> {
            self.0.set(self.0.get() + 1);
            assert!(i < self.row_count());
            match column {
                1 => CellValue::Integer(i as i64),
                _ => CellValue::Text(if i % 2 == 0 { "alpha" } else { "beta" }),
            }
        }
    }
    let src = Billion(Cell::new(0));
    let a = 779_000_000;
    let b = a + 99;
    let key = SortKey::new(1, Ascending);
    let rows = key.sorted_rows(
        &src,
        CellValue::Integer(a as i64),
        CellValue::Integer(b as i64),
    );
    assert_eq!(rows, a..b + 1);
    let mut model = TableModel::new(
        &src,
        [Column::new(1, "ID", 14), Column::new(2, "Category", 15)],
    )
    .unwrap();
    model.project_window(
        &src,
        rows.clone(),
        TableQuery::default(),
        SearchMode::Substring,
    );
    assert_eq!(model.source_window(), rows);
    assert!(model.order_is_implicit());
    assert_eq!(model.source_row(usize::MAX), None);
    assert_eq!(model.source_row(99), Some(b));
    assert_eq!(model.source_row(100), None);
    assert_eq!(model.position(&src, (a - 1) as u64), None);
    assert!(model.select(&src, 4, 1, false));
    assert_eq!(model.selection().unwrap().active.row, (a + 4) as u64);
    assert!(src.0.replace(0) <= 60);
    assert_eq!(model.set_rows(&src, RowScope::Results, true), Some(100));
    assert!(model.selected_rows().contains(&(a as u64)));
    assert!(!model.selected_rows().contains(&0));
    let mut page = crate::PageState::new(NonZeroUsize::new(10).unwrap(), Some(model.len()));
    assert!(page.go_to(1));
    assert_eq!(model.set_rows(&src, RowScope::Page(page), false), Some(10));
    assert!(!model.selected_rows().contains(&((a + 10) as u64)));
    let query = TableQuery {
        search: "bt",
        search_columns: &[2],
        ..TableQuery::default()
    };
    model.project_window(&src, rows.clone(), query, SearchMode::Ranked);
    assert!(!model.order_is_implicit());
    assert_eq!(model.len(), 50);
    assert_eq!(model.source_row(0), Some(a + 1));
    assert!(model.active().is_none());
    assert_eq!(src.0.replace(0), 100); // one search per row in the window
    let mut facets = Facets::default();
    facets.rebuild_window(
        &src,
        model.source_window(),
        2,
        &[2],
        query,
        SearchMode::Ranked,
    );
    assert_eq!(facets.counts.get("beta"), Some(&50));
    assert_eq!(facets.counts.len(), 1);
    model.project_window(
        &src,
        a + 2..usize::MAX,
        TableQuery::default(),
        SearchMode::Substring,
    );
    assert_eq!(model.len(), src.row_count() - a - 2);
    assert_eq!(model.active(), Some((2, 1)));
    model.project_window(&src, b..a, TableQuery::default(), SearchMode::Substring);
    assert!(model.is_empty());
    model.project(&src, TableQuery::default());
    assert_eq!(model.active(), Some((a + 4, 1)));
    // A second search, then fetch the displayed label for each match.
    assert_eq!(src.0.get(), 100 + 50);
}
