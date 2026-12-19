//! Filter queues by team. Count all choices, including unassigned tickets.
use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{
    Block, CellSource, CellValue, FacetIndex, FacetMenu, FacetSelection, Facets, Predicate,
    TableQuery,
};

pub(crate) struct Tickets;
impl CellSource for Tickets {
    fn row_count(&self) -> usize {
        527
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        match column {
            0 => CellValue::Text(["Release", "Review", "Repair", "Restart"][row % 4]),
            1 => match row % 41 {
                0..=13 => CellValue::Text("Developer tools"),
                14..=23 => CellValue::Text("Infrastructure"),
                24..=31 => CellValue::Text("Product"),
                32..=36 => CellValue::Text("Support"),
                37..=39 => CellValue::Text("Billing"),
                _ => CellValue::Empty,
            },
            _ => CellValue::Integer((row % 10) as i64),
        }
    }
}
fn main() {
    let mut checked = FacetSelection::default();
    checked.toggle(Some("Developer tools"));
    checked.toggle(Some("Product"));
    let query = TableQuery {
        filters: &[(1, Predicate::Facet(&checked))],
        ..TableQuery::default()
    };
    let counts = Facets::new(&Tickets, 1, &[0, 1], query);
    let mut menu = FacetIndex::default();
    menu.rebuild(&counts, "", true);
    let mut terminal = Terminal::new(TestBackend::new(42, 8)).unwrap();
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str(" Teams • 527 tickets ");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(
                FacetMenu::new(menu.rows(), &checked).window(0, Some(1)),
                area,
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
