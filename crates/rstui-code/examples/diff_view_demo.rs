//! A selected line in a side-by-side review. Prepare once at the inner width.
use rstui_code::{Diff, Language};
use rstui_core::{Color, Modifier, Style, Terminal, TestBackend};
use rstui_widgets::Block;

fn main() {
    let patch = "--- a/src/queue.rs
+++ b/src/queue.rs
@@ -72,6 +72,7 @@ fn claim()
 let mut next = 0;
 while work.ready() {
-    dispatch(work.pop());
-    next += 1;
+    let batch = work.take(32);
+    next += batch.len();
+    dispatch(batch);
 }
 next
";
    let mut terminal = Terminal::new(TestBackend::new(80, 11)).unwrap();
    let width = Block::bordered().inner(terminal.area()).width;
    let doc = Diff::new(patch)
        .syntax(true)
        .language(Language::Rust)
        .side_by_side()
        .prepare(width);
    let selection = Style::new()
        .bg(Color::Indexed(24))
        .add_modifier(Modifier::BOLD);
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Review   •   queue.rs ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(doc.view(0).highlight_row(4, selection), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
