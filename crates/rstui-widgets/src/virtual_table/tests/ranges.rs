use super::*;

#[test]
fn billion_row_scopes_are_ranges_without_cell_access() {
    let n = 1_000_000_000;
    let source = Source::new(n);
    let mut model = table(&source);
    let mut rows = RowRanges::with_capacity(&source, 4);
    model.project_window(
        &source,
        500..n - 500,
        TableQuery::default(),
        SearchMode::Substring,
    );
    assert_eq!(
        rows.set_rows(&source, &model, RowScope::Source, true),
        Some(n)
    );
    assert_eq!(rows.len(), n);
    assert_eq!(rows.ranges().len(), 1);
    assert_eq!(rows.ranges()[0], 0..n);
    let page = RowScope::Page(PageState::new(
        NonZeroUsize::new(100).unwrap(),
        Some(model.len()),
    ));
    assert_eq!(rows.set_rows(&source, &model, page, false), Some(100));
    assert_eq!(rows.ranges(), &[0..500, 600..n]);
    assert_eq!(
        rows.row_check(&source, &model, RowScope::Results),
        Some(CheckState::Mixed)
    );
    assert_eq!(
        rows.row_check(&source, &model, page),
        Some(CheckState::Unchecked)
    );
    assert_eq!(
        rows.set_rows(&source, &model, RowScope::Results, false),
        Some(n - 1100)
    );
    assert_eq!(rows.ranges(), &[0..500, n - 500..n]);
    assert_eq!(
        rows.set_range(&source, 550..usize::MAX, true),
        Some(n - 1050)
    );
    assert_eq!(rows.set_rows(&source, &model, page, true), Some(50));
    assert_eq!(
        rows.row_check(&source, &model, RowScope::Source),
        Some(CheckState::Checked)
    );
    assert_eq!(source.calls.get(), 0);
    source.rev.set(5);
    assert_eq!(rows.toggle(&source, 900), None);
    assert_eq!(rows.set_range(&source, 0..1, false), None);
    assert_eq!(rows.set_rows(&source, &model, page, false), None);
    assert_eq!(rows.row_check(&source, &model, page), None);
    assert_eq!(rows.len(), n);
    rows.reset(&source);
    assert!(rows.is_empty());
    assert_eq!(rows.row_check(&source, &model, page), None);
    model.project(&source, TableQuery::default());
    assert_eq!(
        rows.row_check(&source, &model, page),
        Some(CheckState::Unchecked)
    );
}

#[test]
fn runs_agree_with_id_selection_after_changes_in_projection_and_scope() {
    let source = Source::new(125);
    let mut model = table(&source);
    let mut rows = RowRanges::with_capacity(&source, 1);
    let mut seed = 0xdeadbeefu64;
    let mut next = |n| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 32) as usize) % n
    };
    let sorts = [SortKey::new(10, SortDirection::Descending)];
    let filters = [(5, Predicate::Contains("rust"))];
    for _ in 0..5_000 {
        let lo = next(126);
        let hi = lo + next(126 - lo);
        let query = TableQuery {
            sort: &sorts[..next(2)],
            filters: &filters[..next(2)],
            ..TableQuery::default()
        };
        model.project_window(&source, lo..hi, query, SearchMode::Substring);
        let mut page = PageState::new(NonZeroUsize::new(next(20) + 1).unwrap(), Some(model.len()));
        page.go_to(next(7));
        let scopes = [RowScope::Page(page), RowScope::Results, RowScope::Source];
        let checked = next(2) != 0;
        match next(8) {
            0 | 1 => {
                let id = 900 + next(125) as u64;
                assert_eq!(rows.toggle(&source, id), Some(model.toggle_row(id)));
            }
            2 => {
                let mut changed = 0;
                for row in lo..hi {
                    let id = source.row_id(row);
                    if model.selected_rows().contains(&id) != checked {
                        model.toggle_row(id);
                        changed += 1;
                    }
                }
                assert_eq!(rows.set_range(&source, lo..hi, checked), Some(changed));
            }
            _ => {
                let scope = scopes[next(3)];
                assert_eq!(
                    rows.set_rows(&source, &model, scope, checked),
                    model.set_rows(&source, scope, checked)
                );
            }
        }
        assert!(rows.ranges().windows(2).all(|w| w[0].end < w[1].start));
        assert!(
            rows.ranges()
                .iter()
                .all(|r| !r.is_empty() && r.end <= source.count)
        );
        assert_eq!(rows.len(), model.selected_rows().len());
        for i in 0..source.count {
            assert_eq!(
                rows.contains(i),
                model.selected_rows().contains(&source.row_id(i))
            );
        }
        for scope in scopes {
            assert_eq!(
                rows.row_check(&source, &model, scope),
                model.row_check(&source, scope)
            );
        }
    }
}

#[test]
fn source_index_checks_paint_like_id_checks_and_clear_on_stale_input() {
    let source = Source::new(12);
    let mut model = table(&source);
    let mut rows = RowRanges::with_capacity(&source, 3);
    model.project(
        &source,
        TableQuery {
            sort: &[SortKey::new(15, SortDirection::Descending)],
            ..TableQuery::default()
        },
    );
    for id in [902, 905, 909] {
        model.toggle_row(id);
        assert_eq!(rows.toggle(&source, id), Some(true));
    }
    let area = Rect::new(0, 0, 50, 17);
    let paint = |model: &TableModel, use_ranges| {
        let mut table = VirtualTable::new(&source, model).gutter(CheckState::Mixed);
        if use_ranges {
            table = table.row_ranges(&rows);
        }
        let mut buf = Buffer::empty(area);
        table.render(area, &mut buf);
        buf
    };
    assert_eq!(paint(&model, false), paint(&model, true));
    model.clear_rows();
    assert_ne!(paint(&model, false), paint(&model, true));
    source.rev.set(3);
    model.project(&source, TableQuery::default());
    assert_eq!(paint(&model, false), paint(&model, true));
}
