//! Exercises [`Grid`] the way a real dashboard will: a framed 2×2 tile grid
//! with a gutter, the caller rendering its own widget into each cell.
//!
//! [`Grid`] is pure layout — it reuses the core `Constraint` divider on each
//! axis (never a new solver), hands back one `Rect` per cell, and owns no
//! state. Running over a [`TestBackend`] keeps it TTY-free, so it doubles as a
//! deterministic snapshot smoke test of the 2-D layout:
//!
//! ```text
//! cargo run -p rstui-widgets --example grid_demo
//! ```

use rstui_core::{Constraint, Terminal, TestBackend};
use rstui_widgets::{Block, Grid, Paragraph};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(40, 11)).expect("TestBackend is infallible");

    terminal
        .draw(|frame| {
            let halves = [Constraint::Ratio(1, 2); 2];
            let grid = Grid::from_slices(&halves, &halves)
                .spacing(1)
                .block(Block::bordered().title_str("dashboard"));
            let area = frame.area();
            grid.render_ref(area, frame.buffer_mut());
            grid.for_each_cell(area, |r, c, cell| {
                let title = rstui_core::format_inline!("tile {r},{c}");
                frame.render_widget(Paragraph::plain(&title).block(Block::bordered()), cell);
            });
        })
        .expect("TestBackend is infallible");

    print!("{}", terminal.backend());
}
