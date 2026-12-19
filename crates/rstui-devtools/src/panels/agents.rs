use crate::{InspectorFields, InspectorPanel, InspectorRow};
use rstui_ai::{AgentForest, PendingQueue, PendingTask, RunState};

/// Inspect run slots, supplied in stable order. Give each slot a
/// non-sensitive label. Worker IDs can be matched against requests in
/// [`PendingQueue`]. No transcript, inputs or results are needed.
pub struct RunPanel<'a> {
    runs: &'a [(&'a str, &'a RunState)],
}
impl<'a> RunPanel<'a> {
    /// Borrow a list of named run states, for instance one per agent.
    #[must_use]
    pub fn new(runs: &'a [(&'a str, &'a RunState)]) -> Self {
        Self { runs }
    }
}
impl InspectorPanel for RunPanel<'_> {
    fn title(&self) -> &str {
        "Runs"
    }
    fn len(&self) -> usize {
        self.runs.len()
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let (label, run) = self.runs[index];
        row.write(format_args!(
            "{label}  {}  attempt {}",
            run.phase().label(),
            run.attempts()
        ));
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let (label, run) = self.runs[index];
        fields.field("Slot", label);
        fields.field("Phase", run.phase().label());
        fields.field("Attempts", run.attempts());
        if let Some(worker) = run.current() {
            fields.field("Worker", worker.get());
        }
        for action in run.actions().into_iter().flatten() {
            fields.field("Available", format_args!("{action:?}"));
        }
    }
}

/// Inspect only visible agents, respecting collapsed branches. Display
/// numeric identities in place of application-supplied names.
impl InspectorPanel for AgentForest {
    fn title(&self) -> &str {
        "Agents"
    }
    fn len(&self) -> usize {
        self.len()
    }
    fn key(&self, index: usize) -> u64 {
        self.row(index).expect("valid agent index").id()
    }
    fn locate(&self, key: u64) -> Option<usize> {
        self.position(key)
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        if let Some(agent) = self.row(index) {
            row.write(format_args!("#{}  {}", agent.id(), agent.phase().label()));
            if agent.loading() {
                row.write("  loading history");
            }
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        if let Some(agent) = self.row(index) {
            fields.field("Agent", agent.id());
            if let Some(parent) = agent.parent_id() {
                fields.field("Parent", parent);
            }
            fields.field("Phase", agent.phase().label());
            fields.field("Page pending", agent.loading());
            fields.field("Selected", self.selected() == Some(agent.id()));
        }
    }
}

/// Only identifiers, request kinds and validation flags are observed.
/// The inspector has no way to approve a tool or open a destination.
impl InspectorPanel for PendingQueue {
    fn title(&self) -> &str {
        "Requests"
    }
    fn len(&self) -> usize {
        self.len()
    }
    fn key(&self, index: usize) -> u64 {
        self.item(index).expect("valid request index").id.get()
    }
    fn locate(&self, key: u64) -> Option<usize> {
        self.position(key)
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        if let Some(entry) = self.item(index) {
            row.write(format_args!(
                "#{}  {}  worker {}",
                entry.id.get(),
                entry.task.kind(),
                entry.owner.get()
            ));
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        if let Some(entry) = self.item(index) {
            fields.field("Request", entry.id.get());
            fields.field("Worker", entry.owner.get());
            fields.field("Kind", entry.task.kind());
            fields.field(
                "Selected",
                self.selected().is_some_and(|item| item.id == entry.id),
            );
            if let PendingTask::Form { model, .. } = &entry.task {
                let state = model.state();
                fields.field("Fields", state.fields().len());
                fields.field("Submitting", state.submitting());
                fields.field("Submit failed", state.submit_error().is_some());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::tests::draw;
    use rstui_ai::{AgentIntent, AgentNode, RunEvent, RunPhase};
    use rstui_widgets::Link;
    #[test]
    fn worker_correlates_with_pending_requests_and_removed_keys_do_not_retarget() {
        let mut run = RunState::default();
        let worker = run.start().unwrap();
        assert!(run.observe(worker, RunEvent::Waiting));
        let mut queue = PendingQueue::default();
        let mut request = || {
            queue
                .push(
                    worker,
                    PendingTask::SignIn(Link::new("private", "https://example.org/private")),
                )
                .unwrap()
        };
        let first = request();
        let second = request();
        let screen = draw(&RunPanel::new(&[("Review", &run)]), 0);
        assert!(screen.contains("Needs input"));
        assert!(screen.contains(&worker.get().to_string()));
        assert_eq!(queue.locate(second.get()), Some(1));
        let screen = draw(&queue, second.get());
        assert!(screen.contains(&format!("worker {}", worker.get())));
        assert!(!screen.contains("private"));
        assert_eq!(queue.selected().unwrap().id, first);
        assert!(queue.signed_in(first));
        assert_eq!(queue.locate(first.get()), None);
        assert_eq!(queue.locate(second.get()), Some(0));
        queue.cancel_run(worker);
        assert!(queue.is_empty());
    }

    #[test]
    fn agent_selection_is_hidden_with_its_branch_and_recovers_after_expansion() {
        let mut agents = AgentForest::new(vec![
            AgentNode::new(2, "private", RunPhase::Waiting).parent(1),
            AgentNode::new(1, "private", RunPhase::Streaming),
        ])
        .unwrap();
        assert_eq!(agents.locate(2), Some(1));
        let text = draw(&agents, 2);
        assert!(text.contains("Needs input") && !text.contains("private"));
        let _ = agents.apply(AgentIntent::Toggle(1));
        assert_eq!(agents.locate(2), None);
        let _ = agents.apply(AgentIntent::Toggle(1));
        assert_eq!(agents.locate(2), Some(1));
    }
}
