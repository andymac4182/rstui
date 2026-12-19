//! Channels · choose several. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, Choice, ComboState, Combobox, FilterBar};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(46, 9)).unwrap();
    let mut options = ComboState::new([
        Choice::new(1, "#build-announcements"),
        Choice::new(2, "#build-tools"),
        Choice::new(3, "#build-archive").disabled(true),
        Choice::new(4, "#build-support"),
        Choice::new(5, "#design"),
    ])
    .multiple(true);
    options.search("build");
    options.set_selected([1, 4]);
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Channels · choose several");
            let mut area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(FilterBar::choices(&options), area);
            area.y += 1;
            area.height -= 1;
            frame.render_widget(Combobox::new(&options).focused(true), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
