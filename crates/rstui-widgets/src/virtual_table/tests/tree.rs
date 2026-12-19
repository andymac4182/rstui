use super::*;

struct Rows {
    rev: Cell<u64>,
    parents: Vec<Option<u64>>,
    detail: Option<(usize, u64)>,
}
impl CellSource for Rows {
    fn revision(&self) -> u64 {
        self.rev.get()
    }
    fn row_count(&self) -> usize {
        self.parents.len()
    }
    fn cell(&self, row: usize, _: u64) -> CellValue<'_> {
        CellValue::Integer(row as i64)
    }
}
impl TreeSource for Rows {
    fn link(&self, row: usize) -> RowLink {
        RowLink {
            parent: self.parents[row],
            detail: self.detail.filter(|(i, _)| *i == row).map(|(_, id)| id),
        }
    }
    fn detail(&self, _row: usize, column: u64) -> CellValue<'_> {
        if column == 1 {
            CellValue::Text("notes")
        } else {
            CellValue::Empty
        }
    }
}
fn model(source: &dyn CellSource) -> TableModel {
    TableModel::new(source, [Column::new(1, "Item", 32)]).unwrap()
}
fn ids(view: TreeRows<'_>) -> Vec<u64> {
    (0..view.row_count()).map(|i| view.row_id(i)).collect()
}
#[test]
fn ordered_forest_retains_expanded_rows_and_detail_identity() {
    let src = Rows {
        rev: Cell::new(0),
        parents: vec![Some(3), Some(3), Some(1), None, None],
        detail: Some((1, 91)),
    };
    let mut tree = TableTree::default();
    let mut input = model(&src);
    tree.project(&src, &input, false).unwrap();
    assert_eq!(ids(tree.view(&src)), [3, 0, 1, 2, 4]);
    assert_eq!(tree.toggle(2), None);
    assert_eq!(tree.toggle_detail(3), None);
    assert_eq!(tree.toggle_detail(1), Some(true));
    let view = tree.view(&src);
    assert_eq!(ids(view), [3, 0, 1, 91, 2, 4]);
    assert_eq!(view.row_index(91), Some(3));
    assert_eq!(view.source_row(3), Some(1));
    assert_eq!(view.cell(3, 1), CellValue::Text("notes"));
    assert_eq!(view.outline(3).unwrap().marker, TreeMarker::Detail);
    let mut display = model(&view);
    display.select(&view, 3, 0, false);
    let area = Rect::new(3, 3, 18, 7);
    let mut buf = Buffer::empty(area);
    let widget = VirtualTable::new(&view, &display).tree_column(1);
    widget.render(area, &mut buf);
    assert_eq!(buf.get(Position::new(3, 4)).unwrap().symbol, '▾');
    assert_eq!(buf.get(Position::new(7, 7)).unwrap().symbol, '↳');
    assert_eq!(
        widget.hit(area, Position::new(7, 7)),
        Some(TableHit::Cell(CellKey::new(91, 1)))
    );
    widget.offsets(0, 5).render(area, &mut buf);
    assert_eq!(buf.get(Position::new(4, 7)).unwrap().symbol, 'n');
    assert_eq!(tree.toggle(1), Some(false));
    assert_eq!(ids(tree.view(&src)), [3, 0, 1, 91, 4]);
    assert_eq!(tree.toggle(3), Some(false));
    assert_eq!(ids(tree.view(&src)), [3, 4]);
    assert!(!display.current(&tree.view(&src)));
    input.project(
        &src,
        TableQuery {
            sort: &[SortKey::new(1, SortDirection::Descending)],
            ..TableQuery::default()
        },
    );
    tree.project(&src, &input, false).unwrap();
    assert_eq!(tree.toggle(3), Some(true));
    assert_eq!(ids(tree.view(&src)), [4, 3, 1, 91, 0]);
    assert_eq!(tree.details().collect::<Vec<_>>(), [1]);
    assert_eq!(tree.collapsed().collect::<Vec<_>>(), [1]);
    tree.restore([], []);
    assert_eq!(ids(tree.view(&src)), [4, 3, 1, 2, 0]);
    src.rev.set(1);
    assert!(ids(tree.view(&src)).is_empty());
    assert_eq!(tree.project(&src, &input, false), Err(TreeError::Stale));
}

#[test]
fn rejects_collisions_and_cycles_and_can_promote_filtered_children() {
    let mut src = Rows {
        rev: Cell::new(0),
        parents: vec![Some(1), Some(0), None],
        detail: None,
    };
    let mut tree = TableTree::default();
    let mut input = model(&src);
    assert_eq!(tree.project(&src, &input, false), Err(TreeError::Cycle));
    assert_eq!(tree.view(&src).row_count(), 0);
    src.parents[1] = None;
    src.detail = Some((1, 2));
    assert_eq!(
        tree.project(&src, &input, false),
        Err(TreeError::Duplicate(2))
    );
    src.detail = None;
    input.project(
        &src,
        TableQuery {
            filters: &[(1, Predicate::Equal(CellValue::Integer(0)))],
            ..TableQuery::default()
        },
    );
    assert_eq!(
        tree.project(&src, &input, false),
        Err(TreeError::MissingParent(1))
    );
    tree.project(&src, &input, true).unwrap();
    assert_eq!(ids(tree.view(&src)), [0]);
    assert_eq!(tree.view(&src).outline(0).unwrap().depth, 0);
}

#[test]
fn tall_hierarchy_uses_iterative_traversal_and_clips_indentation() {
    let src = Rows {
        rev: Cell::new(0),
        parents: (0..100_000u64).map(|i| i.checked_sub(1)).collect(),
        detail: None,
    };
    let mut tree = TableTree::default();
    tree.project(&src, &model(&src), false).unwrap();
    let view = tree.view(&src);
    assert_eq!(view.outline(99_999).unwrap().depth, 99_999);
    let display = model(&view);
    let area = Rect::new(1, 2, 7, 3);
    let mut buf = Buffer::empty(area);
    VirtualTable::new(&view, &display)
        .tree_column(1)
        .offsets(99_998, 0)
        .render(area, &mut buf);
    assert_eq!(buf.get(Position::new(2, 4)).unwrap().symbol, ' ');
    assert_eq!(tree.toggle(0), Some(false));
    assert_eq!(tree.view(&src).row_count(), 1);
}
