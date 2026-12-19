use super::*;

#[test]
fn ranked_search_preserves_ties_and_scores_each_row_once() {
    let src = Source::new(5);
    let mut model = table(&src);
    src.calls.set(0);
    let query = TableQuery {
        search: "RuSt",
        search_columns: &[5],
        ..TableQuery::default()
    };
    model.project_search(&src, query, SearchMode::Ranked);
    assert_eq!(src.calls.get(), 5);
    assert_eq!(model.len(), 3);
    assert_eq!(model.source_row(0), Some(0));
    assert_eq!(model.source_row(1), Some(3));
    assert_eq!(model.source_row(2), Some(2));
    let sort = [SortKey::new(10, SortDirection::Descending)];
    model.project_search(
        &src,
        TableQuery {
            sort: &sort,
            ..query
        },
        SearchMode::Ranked,
    );
    assert_eq!(model.source_row(0), Some(3));
    assert_eq!(model.source_row(1), Some(0));
    model.project(
        &src,
        TableQuery {
            search: "rst",
            ..query
        },
    );
    assert!(model.is_empty());
    model.project_search(
        &src,
        TableQuery {
            search: "rst",
            ..query
        },
        SearchMode::Ranked,
    );
    assert_eq!(model.len(), 3);
    assert!(Predicate::Fuzzy("Rst").accepts(CellValue::Text("Rust")));
    let scores =
        ["rt", "RTree", "#rt", "rust", "remote"].map(|text| fuzzy_rank(text, "rt").unwrap());
    assert!(scores.windows(2).all(|p| p[0] < p[1]));
    assert_eq!(fuzzy_rank("札幌駅", "札駅"), Some(0x8001_0000));
    assert_eq!(fuzzy_rank("日本語", "本語日"), None);
    assert_eq!(fuzzy_rank("", ""), Some(0));
}

#[test]
fn counts_ignore_only_their_own_filters_and_preserve_missing() {
    let src = Source::new(5);
    let mut selection = FacetSelection::default();
    assert!(selection.accepts(CellValue::Empty));
    selection.toggle(None);
    assert!(!selection.accepts(CellValue::Text("")));
    assert!(!selection.accepts(CellValue::Text("(missing)")));
    selection.toggle(Some("2"));
    assert!(selection.accepts(CellValue::Integer(2)));
    assert_eq!(selection.len(), 2);
    let query = TableQuery {
        filters: &[
            (10, Predicate::Facet(&selection)),
            (10, Predicate::Missing(true)),
            (5, Predicate::Fuzzy("rS")),
        ],
        ..TableQuery::default()
    };
    let mut counts = Facets::new(&src, 10, &[5], query);
    assert_eq!(counts.counts.len(), 3);
    assert_eq!(counts.counts["10"], 1);
    assert_eq!(counts.missing, 0);
    counts.rebuild(&src, 10, &[5], TableQuery::default(), SearchMode::Ranked);
    let mut index = FacetIndex::new(&counts);
    index.rebuild(&counts, "", true);
    assert_eq!(
        index.rows()[0],
        FacetValue {
            label: Some("2"),
            count: 2
        }
    );
    let menu = FacetMenu::new(index.rows(), &selection).window(usize::MAX, Some(3));
    let area = Rect::new(3, 1, 17, 2);
    let mut buf = Buffer::empty(area);
    menu.render(area, &mut buf);
    assert_eq!(
        menu.hit_test(area, Position::new(4, 2)),
        Some(FacetValue {
            label: None,
            count: 1
        })
    );
    assert_eq!(buf.get(Position::new(4, 2)).unwrap().symbol, 'x');
    assert_eq!(buf.get(Position::new(19, 2)).unwrap().symbol, '1');
    assert_eq!(menu.hit_test(area, Position::new(2, 2)), None);
    index.rebuild(&counts, "MISS", false);
    assert_eq!(index.rows().len(), 1);
    selection.clear();
    assert!(selection.is_empty());
    counts.rebuild(
        &src,
        10,
        &[5],
        TableQuery {
            search: "rst",
            ..TableQuery::default()
        },
        SearchMode::Ranked,
    );
    assert_eq!(counts.missing, 0);
    assert_eq!(counts.counts["2"], 1);
    counts.rebuild(
        &src,
        10,
        &[5],
        TableQuery {
            search: "tui",
            ..TableQuery::default()
        },
        SearchMode::Ranked,
    );
    assert_eq!(counts.counts.len(), 1);
    assert_eq!(counts.min, counts.max);
}

#[test]
fn rules_keep_priority_and_their_hit_targets_in_narrow_views() {
    let mut rules = TableControls::default();
    assert!(rules.toggle_group(5));
    assert!(rules.toggle_group(10));
    assert_eq!(rules.move_group(1, isize::MIN), Some(0));
    assert_eq!(rules.groups(), [10, 5]);
    rules.toggle_sort(5, false);
    let key = SortKey {
        column: 10,
        direction: SortDirection::Ascending,
        missing_last: false,
    };
    rules.set_sort(key);
    rules.toggle_sort(10, true);
    assert_eq!(rules.move_sort(1, -1), Some(0));
    assert_eq!(
        rules.sorts()[0],
        SortKey {
            direction: SortDirection::Descending,
            ..key
        }
    );
    rules.toggle_sort(10, true);
    assert_eq!(rules.sorts().len(), 1);
    rules.toggle_sort(5, false);
    assert_eq!(rules.sorts()[0].direction, SortDirection::Descending);
    let model = table(&Source::new(5));
    let predicates = [
        (10, Predicate::Equal(CellValue::Integer(2))),
        (999, Predicate::Missing(false)),
    ];
    for strip in [
        FilterBar::new(&model.columns, &predicates),
        FilterBar::grouping(&model.columns, rules.groups()),
        FilterBar::sorting(&model.columns, rules.sorts()),
    ] {
        for width in 0..=38 {
            let area = Rect::new(3, 1, width, 2);
            let mut buf = Buffer::empty(area);
            strip.render(area, &mut buf);
            for x in area.x..area.right() {
                let pos = Position::new(x, 1);
                let is_close = buf.get(pos).unwrap().symbol == '×';
                assert_eq!(
                    matches!(strip.hit_test(area, pos), Some(FilterHit::Remove(_))),
                    is_close
                );
                assert!(strip.hit_test(area, Position::new(x, 2)).is_none());
            }
        }
    }
    let strip = FilterBar::grouping(&model.columns, rules.groups()).window(1, Some(1));
    assert_eq!(
        strip.hit_test(Rect::new(4, 1, 20, 1), Position::new(4, 1)),
        Some(FilterHit::Field(1))
    );
    assert_eq!(rules.remove_group(1), Some(5));
    assert!(!rules.toggle_group(10));
    assert_eq!(rules.move_sort(1, 3), None);
    assert_eq!(rules.remove_sort(1), None);
    rules.clear();
    assert!(rules.sorts().is_empty());
}
