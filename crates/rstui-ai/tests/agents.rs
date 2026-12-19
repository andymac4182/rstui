//! Stable tickets, borrowed hit testing, deep hierarchy and queued interrupts.
use rstui_ai::*;
use rstui_core::{Buffer, KeyCode, Position, Rect, RequestId, Widget};
use rstui_widgets::{
    FieldKind, FieldSpec, FormModel, Link, SubmitBlocked, virtual_table::TreeError,
};

fn node(id: u64) -> AgentNode {
    AgentNode::new(id, format!("A{id}"), RunPhase::Streaming)
}

#[test]
fn history_is_loaded_once_per_expansion_and_stale_pages_are_ignored() {
    let mut forest = AgentForest::new(vec![
        node(2).parent(1),
        node(1).earlier(true),
        node(3).parent(1),
        node(4),
    ])
    .unwrap();
    assert_eq!(forest.selected(), Some(1));
    assert_eq!(
        (0..4)
            .map(|i| forest.row(i).unwrap().id())
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert!(forest.apply(AgentIntent::Toggle(1)).is_none());
    assert_eq!(forest.len(), 2);
    assert!(forest.apply(AgentIntent::Select(2)).is_none());
    assert_eq!(forest.selected(), Some(1));
    assert!(forest.set_phase(2, RunPhase::Complete));
    let first = forest.apply(AgentIntent::Toggle(1)).unwrap();
    assert_eq!(first.agent, 1);
    assert!(forest.get(1).unwrap().loading());
    assert_eq!(forest.row(1).unwrap().phase(), RunPhase::Complete);
    assert!(forest.apply(AgentIntent::Earlier(1)).is_none());
    assert!(forest.finish(first, HistoryOutcome::Failed));
    let second = forest.apply(AgentIntent::Earlier(1)).unwrap();
    assert!(!forest.finish(first, HistoryOutcome::More));
    assert!(forest.finish(second, HistoryOutcome::Cancelled));
    let third = forest.apply(AgentIntent::Earlier(1)).unwrap();
    assert!(forest.finish(third, HistoryOutcome::More));
    let fourth = forest.apply(AgentIntent::Earlier(1)).unwrap();
    forest
        .replace(vec![node(3).parent(1), node(1).earlier(true)])
        .unwrap();
    assert!(!forest.finish(fourth, HistoryOutcome::More));
    let last = forest.apply(AgentIntent::Earlier(1)).unwrap();
    assert!(forest.finish(last, HistoryOutcome::Complete));
    assert!(forest.apply(AgentIntent::Earlier(1)).is_none());
}

#[test]
fn invalid_replacements_preserve_the_old_forest_and_selection() {
    let mut f = AgentForest::new(vec![node(1), node(2).parent(1)]).unwrap();
    assert!(f.apply(AgentIntent::Toggle(1)).is_none());
    assert_eq!(
        f.replace(vec![node(3).parent(4)]),
        Err(TreeError::MissingParent(4))
    );
    assert_eq!(
        f.replace(vec![node(2), node(2)]),
        Err(TreeError::Duplicate(2))
    );
    assert_eq!(
        f.replace(vec![node(3).parent(4), node(4).parent(3)]),
        Err(TreeError::Cycle)
    );
    assert_eq!(f.len(), 1);
    f.replace(vec![node(9), node(1), node(2).parent(1), node(3).parent(1)])
        .unwrap();
    assert_eq!(f.selected(), Some(1));
    assert_eq!(f.len(), 2);
}

#[test]
fn deep_navigation_and_hit_testing_follow_rows_not_source_order() {
    let mut forest = AgentForest::new(
        (0..100_000)
            .rev()
            .map(|i| {
                if i == 0 {
                    node(i)
                } else {
                    node(i).parent(i - 1).earlier(true)
                }
            })
            .collect(),
    )
    .unwrap();
    let a = Rect::new(5, 2, 64, 6);
    let last = AgentTree::new(&forest).key(KeyCode::End, a).unwrap();
    assert!(forest.apply(last).is_none());
    assert_eq!(forest.selected(), Some(99_999));
    let first = forest.reveal(0, a.height);
    assert_eq!(first, 99_994);
    let tree = AgentTree::new(&forest).offset(first);
    let mut buf = Buffer::empty(a);
    tree.render(a, &mut buf);
    assert_eq!(
        tree.intent_at(Position::new(68, 7), a),
        Some(AgentIntent::Earlier(99_999))
    );
    assert_eq!(tree.intent_at(Position::new(69, 7), a), None);
    assert_eq!(
        tree.key(KeyCode::Left, a),
        Some(AgentIntent::Select(99_998))
    );
    let marker = a
        .positions()
        .find(|&p| buf.get(p).unwrap().symbol == '▾')
        .unwrap();
    assert_eq!(
        tree.intent_at(marker, a),
        Some(AgentIntent::Toggle(first as u64))
    );
    let empty = AgentTree::new(&forest).offset(usize::MAX);
    assert_eq!(empty.intent_at(Position::new(5, 3), a), None);
    empty.render(a, &mut buf);
}

fn permission(call: &str) -> PendingTask {
    PendingTask::Approval(ToolUiPart {
        tool_call_id: call.into(),
        tool_name: "Read notes".into(),
        state: ToolState::ApprovalRequested,
        input: Some(serde_json::json!({"file":"private"})),
        output: None,
        error_text: None,
    })
}
fn question() -> PendingTask {
    PendingTask::Form {
        title: "Name".into(),
        model: Box::new(
            FormModel::new([FieldSpec::new(42, "Name", FieldKind::Text).required()]).unwrap(),
        ),
    }
}
fn login() -> PendingTask {
    PendingTask::SignIn(Link::new("Documents", "https://example.org/private"))
}

#[test]
fn stale_clicks_do_not_approve_the_next_call_and_sign_in_requires_confirmation() {
    use ConfirmationIntent::{Approve, Deny};
    let worker = RequestId::next();
    let other = RequestId::next();
    let mut queue = PendingQueue::default();
    let first = queue.push(worker, permission("1")).unwrap();
    assert!(queue.push(worker, permission("1")).is_none());
    assert!(queue.push(worker, permission("")).is_none());
    let second = queue.push(other, permission("1")).unwrap();
    let third = queue.push(other, login()).unwrap();
    let area = Rect::new(1, 1, 54, 12);
    let intent = PendingActions::new(&queue).intent_at(Position::new(3, 5), area);
    assert_eq!(intent, Some(PendingIntent::Decide(first, Approve)));
    assert_eq!(queue.cancel_run(worker), 1);
    assert!(queue.decide(first, Approve).is_none());
    assert_eq!(queue.selected().unwrap().id, second);
    assert!(!queue.select(1, second));
    assert!(queue.sign_in(third).is_none());
    assert!(queue.decide(third, Deny).is_none());
    let decision = queue.decide(second, Deny).unwrap();
    assert_eq!(decision.owner, other);
    assert_eq!(decision.tool.state, ToolState::ApprovalResponded);
    assert_eq!(decision.decision, Deny);
    assert!(queue.decide(second, Deny).is_none());
    assert_eq!(
        queue.sign_in(third).unwrap().href,
        "https://example.org/private"
    );
    assert_eq!(queue.len(), 1);
    assert!(queue.signed_in(third));
    assert!(!queue.signed_in(third));
    assert!(queue.is_empty());
}

#[test]
fn a_pending_form_stays_on_failure_and_late_replies_cannot_complete_a_replacement() {
    let owner = RequestId::next();
    let mut queue = PendingQueue::default();
    let form = queue.push(owner, question()).unwrap();
    let link = queue.push(owner, login()).unwrap();
    assert_eq!(queue.submit(form).unwrap_err(), SubmitBlocked::Invalid(42));
    assert!(queue.form_mut(form).unwrap().set(42, "Release"));
    let job = queue.submit(form).unwrap().unwrap();
    assert_eq!(queue.submit(form).unwrap_err(), SubmitBlocked::Busy);
    assert!(queue.finish_submit(form, &job, Err("retry".into())));
    assert_eq!(queue.form_mut(form).unwrap().value(42), Some("Release"));
    let retry = queue.submit(form).unwrap().unwrap();
    assert!(!queue.finish_submit(form, &job, Ok(())));
    assert!(queue.select(1, link));
    assert!(queue.finish_submit(form, &retry, Ok(())));
    assert_eq!(queue.selected().unwrap().id, link);
    let replacement = queue.push(owner, question()).unwrap();
    assert!(queue.select(1, replacement));
    assert!(queue.form_mut(replacement).unwrap().set(42, "new"));
    let late = queue.submit(replacement).unwrap().unwrap();
    assert_eq!(queue.cancel_run(owner), 2);
    assert!(!queue.finish_submit(replacement, &late, Ok(())));
    assert!(queue.is_empty());
}

#[test]
fn no_partial_approval_targets_or_payloads_leak_from_a_small_pane() {
    let mut q = PendingQueue::default();
    let worker = RequestId::next();
    let id = q.push(worker, permission("call")).unwrap();
    let _link = q.push(worker, login()).unwrap();
    let _form = q.push(worker, question()).unwrap();
    let mut buf = Buffer::empty(Rect::new(0, 0, 65, 13));
    for width in [0, 1, 2, 4, 11, 15, 19, 20, 35, 60] {
        for height in 0..10 {
            let area = Rect::new(2, 3, width, height);
            for selected in 0..3 {
                assert!(q.select(selected, q.item(selected).unwrap().id));
                let w = PendingActions::new(&q).offset(usize::MAX);
                buf.reset();
                w.render(area, &mut buf);
                let screen: String = buf.cells().iter().map(|c| c.symbol).collect();
                assert!(!screen.contains("private"));
                assert_eq!(
                    w.action_key(KeyCode::Char('y'), area).is_some(),
                    screen.contains("[ Approve ] [ Deny ]")
                );
                assert_eq!(
                    w.action_key(KeyCode::Char('n'), area).is_some(),
                    screen.contains("[ Approve ] [ Deny ]")
                );
                assert_eq!(
                    w.action_key(KeyCode::Enter, area).is_some(),
                    screen.contains("[ Sign in ]")
                );
                for p in buf.area().positions() {
                    let intent = w.intent_at(p, area);
                    if !area.contains(p) {
                        assert_eq!(buf.get(p).unwrap(), &Default::default());
                        assert!(intent.is_none());
                    }
                    if let Some(PendingIntent::Decide(ticket, _)) = intent {
                        assert_eq!(ticket, id);
                        assert!(screen.contains("[ Approve ] [ Deny ]"));
                    }
                }
            }
        }
    }
}

#[test]
fn stopping_drops_all_history_replies_even_for_a_hidden_child() {
    let mut forest =
        AgentForest::new(vec![node(1).earlier(true), node(2).parent(1).earlier(true)]).unwrap();
    let child = forest.apply(AgentIntent::Earlier(2)).unwrap();
    let parent = forest.apply(AgentIntent::Earlier(1)).unwrap();
    assert!(forest.apply(AgentIntent::Toggle(1)).is_none());
    assert_eq!(forest.cancel_history(), 2);
    assert_eq!(forest.cancel_history(), 0);
    assert!(!forest.finish(child, HistoryOutcome::Complete));
    let next = forest.apply(AgentIntent::Toggle(1)).unwrap();
    assert!(!forest.finish(parent, HistoryOutcome::Complete));
    assert!(forest.finish(next, HistoryOutcome::Complete));
}

#[test]
fn approval_ids_recycle_on_cancellation_and_answer() {
    let mut q = PendingQueue::default();
    let owner = RequestId::next();
    for i in 0..10000 {
        let name = i.to_string();
        assert!(q.push(owner, permission(&name)).is_some());
        assert!(q.push(owner, permission(&name)).is_none());
    }
    let first = q.selected().unwrap().id;
    assert!(q.decide(first, ConfirmationIntent::Deny).is_some());
    assert!(q.push(owner, permission("0")).is_some());
    assert_eq!(q.cancel_run(owner), 10000);
    assert!(q.push(owner, permission("0")).is_some());
}

#[test]
fn queue_lookup_matches_an_ordered_reference_across_wraparound_and_gaps() {
    let mut q = PendingQueue::default();
    let mut expected = std::collections::VecDeque::new();
    let owners = [RequestId::next(), RequestId::next(), RequestId::next()];
    for i in 0..16_384 {
        let owner = owners[i % owners.len()];
        let id = q.push(owner, login()).unwrap();
        expected.push_back((owner, id));
        if i % 3 == 0 {
            let (_, gone) = expected.pop_front().unwrap();
            assert!(q.signed_in(gone));
            assert!(!q.signed_in(gone));
            assert_eq!(q.position(gone.get()), None);
        }
        if i % 11 == 0 && !expected.is_empty() {
            let index = expected.len() / 2;
            let (_, gone) = expected.remove(index).unwrap();
            assert!(q.signed_in(gone));
        }
        if i % 701 == 0 {
            let before = expected.len();
            expected.retain(|(worker, _)| *worker != owner);
            assert_eq!(q.cancel_run(owner), before - expected.len());
        }
        if i % 71 == 0 {
            assert_eq!(q.len(), expected.len());
            for (index, (_, id)) in expected.iter().enumerate() {
                assert_eq!(q.item(index).unwrap().id, *id);
                assert_eq!(q.position(id.get()), Some(index));
            }
            for worker in owners {
                assert_eq!(q.position(worker.get()), None);
            }
        }
    }
    let form = q.push(owners[0], question()).unwrap();
    assert!(!q.signed_in(form));
    assert_eq!(q.position(form.get()), Some(expected.len()));
}
