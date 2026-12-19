use super::*;

struct Letters;
impl CellSource for Letters {
    fn row_count(&self) -> usize {
        10
    }
    fn cell(&self, row: usize, col: u64) -> CellValue<'_> {
        if row == 0 && col == 1 {
            CellValue::Text("ABCDEFGHIJKLMNOPQRS\nabcdefghijklmnopqrs")
        } else {
            CellValue::Text("...")
        }
    }
}

fn line(buf: &Buffer, y: u16) -> String {
    let a = buf.area();
    (a.x..a.right())
        .map(|x| buf.get(Position::new(x, y)).unwrap().symbol)
        .collect()
}

#[test]
fn data_and_band_spans_have_one_owner_even_across_pins_and_gaps() {
    let model = TableModel::new(
        &Letters,
        (1..=5).map(|i| {
            Column::new(i, "col", 3).pinned(match i {
                1 => Pin::Start,
                5 => Pin::End,
                _ => Pin::None,
            })
        }),
    )
    .unwrap();
    let mut layout = TableLayout::default();
    layout.header(0, 0..5, "0123456789012345678").unwrap();
    layout.footer(0, 0..5, "ABCDEFGHIJKLMNOPQRS").unwrap();
    layout.merge(0..2, 0..5).unwrap();
    let table = VirtualTable::new(&Letters, &model)
        .layout(&layout)
        .offsets(0, 4)
        .gutter(CheckState::Mixed);
    let area = Rect::new(4, 3, 13, 6);
    let mut buf = Buffer::empty(area);
    table.render(area, &mut buf);
    assert_eq!(line(&buf, 3), "   0123890678");
    assert_eq!(line(&buf, 4), "[-]col colcol");
    assert_eq!(line(&buf, 5), "[ ]ABCDIJKQRS");
    assert_eq!(line(&buf, 6), "[ ]abcdijkqrs");
    assert_eq!(line(&buf, 8), "   ABCDIJKQRS");
    assert_eq!(
        table.target(area, Position::new(4, 4)),
        Some(TableTarget::All)
    );
    assert_eq!(
        table.target(area, Position::new(5, 6)),
        Some(TableTarget::Row(1))
    );
    for x in 7..17 {
        assert_eq!(
            table.target(area, Position::new(x, 3)),
            Some(TableTarget::Header(0, 1))
        );
        assert_eq!(
            table.target(area, Position::new(x, 8)),
            Some(TableTarget::Footer(0, 1))
        );
        for y in [5, 6] {
            assert_eq!(
                table.hit(area, Position::new(x, y)),
                Some(TableHit::Cell(CellKey::new(0, 1)))
            );
        }
    }
    assert_eq!(table.owner(1, 4), Some(CellKey::new(0, 1)));
    for pos in [
        Position::new(4, 3),
        Position::new(12, 4),
        Position::new(8, 6),
        Position::new(13, 8),
    ] {
        let mut crop = Buffer::empty(Rect::new(pos.x, pos.y, 3, 1));
        table.render(area, &mut crop);
        for x in pos.x..pos.x + 3 {
            assert_eq!(
                crop.get(Position::new(x, pos.y)),
                buf.get(Position::new(x, pos.y))
            );
        }
    }
}

#[test]
fn spans_are_sparse_validated_and_allow_reuse() {
    let mut layout = TableLayout::default();
    layout.merge(30..1_000_000_000, 4..6).unwrap();
    layout.merge(28..100, 0..3).unwrap();
    layout.merge(40..90, 7..10).unwrap();
    assert_eq!(layout.merge(80..81, 5..7), Err(SpanError::Overlap));
    assert_eq!(layout.merge(0..31, 3..7), Err(SpanError::Overlap));
    assert_eq!(layout.merge(0..0, 3..7), Err(SpanError::Empty));
    assert_eq!(layout.owner(999_999_999, 5), (30, 4));
    layout.clear();
    assert_eq!(layout.owner(999_999_999, 5), (999_999_999, 5));
    for i in 0..10_000 {
        layout.header(1, i * 2..i * 2 + 2, "group").unwrap();
    }
    assert_eq!(layout.header(1, 8..11, "other"), Err(SpanError::Overlap));
    let model = TableModel::new(&Letters, (0..20_000).map(|i| Column::new(i, "c", 2))).unwrap();
    let view = VirtualTable::new(&Letters, &model)
        .layout(&layout)
        .offsets(0, usize::MAX);
    assert_eq!(
        view.target(Rect::new(0, 0, 12, 5), Position::new(11, 1)),
        Some(TableTarget::Header(1, 19_998))
    );
}

#[test]
fn clipped_spans_include_the_owner_outside_the_current_page() {
    let mut layout = TableLayout::default();
    layout.merge(0..2, 0..2).unwrap();
    let mut page = PageState::new(NonZeroUsize::new(1).unwrap(), Some(10));
    page.advance();
    let model =
        TableModel::new(&Letters, [Column::new(1, "A", 3), Column::new(2, "B", 3)]).unwrap();
    let table = VirtualTable::new(&Letters, &model)
        .layout(&layout)
        .page(page)
        .offsets(0, 3);
    let a = Rect::new(1, 0, 1, 2);
    let mut b = Buffer::empty(a);
    table.render(a, &mut b);
    assert_eq!(line(&b, 1), "d");
    assert_eq!(
        table.hit(a, Position::new(1, 1)),
        Some(TableHit::Cell(CellKey::new(0, 1)))
    );
    for w in 0..8 {
        for h in 0..5 {
            let area = Rect::new(0, 0, w, h);
            let mut b = Buffer::empty(area);
            let table = table.gutter(CheckState::Checked);
            table.render(area, &mut b);
            for y in 0..h {
                for x in 0..w {
                    let _ = table.target(area, Position::new(x, y));
                }
            }
        }
    }
}

#[test]
fn selection_scope_respects_filter_paging_and_source_revisions() {
    let src = Source::new(10);
    let mut model = table(&src);
    let page = RowScope::Page(PageState::new(NonZeroUsize::new(2).unwrap(), Some(10)));
    assert_eq!(model.set_rows(&src, page, true), Some(2));
    assert_eq!(model.row_check(&src, page), Some(CheckState::Checked));
    assert_eq!(
        model.row_check(&src, RowScope::Source),
        Some(CheckState::Mixed)
    );
    model.project(
        &src,
        TableQuery {
            filters: &[(5, Predicate::Contains("new"))],
            ..TableQuery::default()
        },
    );
    assert_eq!(
        model.row_check(&src, RowScope::Results),
        Some(CheckState::Unchecked)
    );
    assert_eq!(model.set_rows(&src, RowScope::Results, true), Some(2));
    assert_eq!(model.selected_rows().len(), 4);
    assert_eq!(model.set_rows(&src, RowScope::Results, false), Some(2));
    assert_eq!(
        model.row_check(&src, RowScope::Results),
        Some(CheckState::Unchecked)
    );
    src.rev.set(8);
    assert_eq!(model.set_rows(&src, RowScope::Source, false), None);
    assert_eq!(model.selected_rows().len(), 2);
}
