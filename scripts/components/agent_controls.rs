fn agent_controls_updates() {
    use rstui_ai::*;
    use rstui_core::{Buffer, KeyCode, Position, Rect, RequestId, Widget};
    use rstui_widgets::{FieldKind, FieldSpec, FormModel, Link};
    let mut buf = Buffer::empty(Rect::new(0, 0, 400, 120));
    let area = buf.area();
    let mut agents = AgentForest::new(
        (0..100_000)
            .map(|i| {
                let node = AgentNode::new(i, "Review", RunPhase::Streaming).earlier(true);
                if i == 0 { node } else { node.parent(0) }
            })
            .collect(),
    )
    .unwrap();
    let owner = RequestId::next();
    let mut queue = PendingQueue::default();
    let mut last = None;
    for _ in 0..9_999 {
        last = queue.push(
            owner,
            PendingTask::SignIn(Link::new("Demo", "https://example.org")),
        );
    }
    let sign_in = last.unwrap();
    let model = FormModel::new([FieldSpec::new(1, "Branch", FieldKind::Text)]).unwrap();
    let form = queue
        .push(
            owner,
            PendingTask::Form {
                title: "Release".into(),
                model: Box::new(model),
            },
        )
        .unwrap();
    let mut step = |i: u64| {
        let id = 99_999 - i % 40;
        let request = agents.apply(AgentIntent::Earlier(id)).unwrap();
        assert!(agents.finish(request, HistoryOutcome::More));
        assert!(agents.set_phase(id, RunPhase::Waiting));
        let first = agents.reveal(0, area.height);
        let tree = AgentTree::new(&agents).offset(first);
        assert_eq!(
            tree.intent_at(Position::new(399, 119), area),
            Some(AgentIntent::Earlier(id))
        );
        assert_eq!(tree.key(KeyCode::Home, area), Some(AgentIntent::Select(0)));
        tree.render(area, &mut buf);
        assert!(if i % 2 == 0 {
            queue.select(9999, form)
        } else {
            queue.select(9998, sign_in)
        });
        let pending = PendingActions::new(&queue);
        assert!(pending.intent_at(Position::new(2, 0), area).is_some());
        pending.render(area, &mut buf);
        std::hint::black_box(&buf);
    };
    step(0);
    step(1);
    let start = snapshot();
    for i in 0..1000 {
        step(i);
    }
    check_allocations(
        start,
        "1,000 history requests, agent jumps and reviews over 100,000 agents and 10,000 requests",
    );
}
