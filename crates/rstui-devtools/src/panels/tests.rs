use super::*;
use crate::{Inspector, InspectorPanel, InspectorState};
use rstui_core::{Terminal, TestBackend, VirtualAxis};
use rstui_widgets::{AxisWindow, CellSource, CellValue, Column, FormState, TableModel};

fn draw(panel: &dyn InspectorPanel, selection: u64) -> String {
    let mut state = InspectorState::default();
    state.select(selection);
    let mut terminal = Terminal::new(TestBackend::new(180, 28)).unwrap();
    terminal
        .draw(|frame| frame.render_widget(Inspector::new(&[panel], &state), frame.area()))
        .unwrap();
    terminal.backend().to_string()
}

#[test]
fn form_hides_text_but_tracks_a_field_after_edits_and_moves() {
    let mut form = FormState::new();
    form.register(77, "private label");
    form.register(0, "Other");
    form.validate(77, Err("private error".to_owned()));
    form.move_to(77, 1);
    let panel = FormPanel::new(&form);
    assert_eq!(panel.locate(77), Some(1));
    assert_eq!(panel.key(0), 0);
    let text = draw(&panel, 77);
    assert!(text.contains("invalid"));
    assert!(!text.contains("private"));
    let text = draw(&panel.show_labels(true).show_errors(true), 77);
    assert!(text.contains("private label") && text.contains("private error"));
    form.remove(77);
    assert_eq!(FormPanel::new(&form).locate(77), None);
}

#[test]
fn table_reports_stale_projection_without_requesting_any_cell() {
    struct Source(u64);
    impl CellSource for Source {
        fn row_count(&self) -> usize {
            1_000_000
        }
        fn revision(&self) -> u64 {
            self.0
        }
        fn cell(&self, _: usize, _: u64) -> CellValue<'_> {
            panic!("hidden")
        }
    }
    let mut model = TableModel::new(&Source(0), [Column::new(1, "hidden", 4)]).unwrap();
    model.toggle_row(4);
    assert!(!draw(&TablePanel::new(&Source(0), &model), 0).contains("stale"));
    for i in 0..5 {
        let text = draw(&TablePanel::new(&Source(1), &model), i);
        assert!(text.contains("stale"));
        assert!(!text.contains("hidden"));
        assert!(text.contains("1000000 rows") && text.contains("Selection  1 rows"));
    }
}

#[test]
fn viewport_explains_fixed_and_scrolling_bands_at_a_large_offset() {
    let axis = VirtualAxis::uniform(1_000_000, 1);
    let windows = [("Rows", AxisWindow::new(&axis, 800_000, 120).pinned(1, 2))];
    let text = draw(&ViewportPanel::new(&windows), 0);
    assert!(text.contains("0..1 items"));
    assert!(text.contains("800001..800118 items"));
    assert!(text.contains("999998..1000000 items"));
}

#[cfg(feature = "cache-stats")]
#[test]
fn cache_rates_distinguish_zero_hits_from_unused_categories() {
    use rstui_widgets::RenderCache;
    let mut cache = RenderCache::new();
    cache.scope(|| {
        let _ = RenderCache::lines("a", 0u8, Vec::new);
        let text = draw(&RenderCache::current_stats().unwrap(), 1);
        assert!(text.contains("Lines  0.0% hits"));
        assert!(text.contains("Diagrams  no lookups"));
        let _ = RenderCache::lines("a", 0u8, Vec::new);
    });
    assert!(draw(&cache.stats(), 1).contains("50.00%"));
}
