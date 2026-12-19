//! An agent supervising two branches, with history loading on demand.
use rstui_ai::{AgentForest, AgentIntent, AgentNode, AgentTree, RunPhase};
use rstui_core::{Terminal, TestBackend};
use rstui_widgets::Block;

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(65, 9)).unwrap();
    let mut forest = AgentForest::new(vec![
        AgentNode::new(1, "Release lead", RunPhase::Streaming).earlier(true),
        AgentNode::new(2, "Reviewer", RunPhase::Streaming)
            .parent(1)
            .earlier(true),
        AgentNode::new(3, "Check examples", RunPhase::Complete).parent(2),
        AgentNode::new(4, "Read benchmark report", RunPhase::Streaming).parent(2),
        AgentNode::new(5, "Packaging", RunPhase::Waiting).parent(1),
        AgentNode::new(6, "Verify changes", RunPhase::Complete).parent(5),
        AgentNode::new(7, "Write release notes", RunPhase::Paused)
            .parent(1)
            .earlier(true),
    ])
    .unwrap();
    let _page = forest.apply(AgentIntent::Earlier(2)).unwrap();
    let _ = forest.apply(AgentIntent::Select(5));
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Build team ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(AgentTree::new(&forest), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
