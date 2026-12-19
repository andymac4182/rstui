use super::*;
use crate::{Inspector, InspectorPanel, InspectorState};
use rstui_core::{Terminal, TestBackend, VirtualAxis};
use rstui_widgets::{AxisWindow, CellSource, CellValue, Column, FormState, TableModel};

pub(super) fn draw(panel: &dyn InspectorPanel, selection: u64) -> String {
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
fn hidden_form_branches_are_identifiable_without_revealing_their_drafts() {
    use rstui_widgets::{FieldKind, FieldSpec, FormModel};
    let mut model = FormModel::new([
        FieldSpec::new(8, "Use a proxy", FieldKind::Toggle),
        FieldSpec::new(9, "Server", FieldKind::Text)
            .initial("private draft")
            .when_toggle(8, true),
    ])
    .unwrap();
    let text = draw(&FormPanel::new(model.state()), 9);
    assert!(text.contains("hidden") && text.contains("Active"));
    assert!(!text.contains("private draft"));
    model.set(8, "true");
    let text = draw(&FormPanel::new(model.state()), 9);
    assert!(!text.contains("hidden"));
    assert!(!text.contains("private draft"));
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

#[cfg(feature = "data")]
mod data {
    use super::{QueryPanel, RoutePanel, draw};
    use crate::InspectorPanel;
    use rstui_data::{
        CachePolicy, Document, Guard, JsonFile, Location, PacerStats, Page, PageLoader, PageTarget,
        QueryGraph, ResourceCache, Retry, RouteAction, RouteStack, Router, SyncFailure, SyncQueue,
        SyncReply, SyncWork,
    };
    use std::{
        num::NonZeroUsize,
        time::{Duration, Instant},
    };

    #[test]
    fn queries_show_the_scheduler_before_a_cache_entry_exists() {
        let now = Instant::now();
        let mut graph = QueryGraph::<_, _, ()>::new(
            CachePolicy::default(),
            ["secret1", "secret2"],
            [("secret1", "secret2")],
        )
        .unwrap();
        graph.set_limit(1);
        graph.watch(&["secret2"], now).unwrap();
        let mut health =
            rstui_data::Reachability::new(1, Duration::from_secs(1), Duration::from_secs(30));
        health.set_online(false, now);
        let deadline = health.deadline();
        let panel = QueryPanel::graph(&graph, now).connection(&health);
        assert_eq!(panel.len(), 2);
        let text = draw(&panel, 1);
        assert!(
            text.contains("Waiting") && text.contains("not cached") && !text.contains("secret")
        );
        assert!(text.contains("Offline"));
        assert_eq!(health.deadline(), deadline);
        let first = graph.request(now).unwrap();
        assert_eq!(graph.queued(), 0);
        assert!(draw(&QueryPanel::graph(&graph, now), 0).contains("Loading"));
        graph.apply(first.finish(Ok("secret result")), now);
        assert_eq!(graph.queued(), 1);
        let later = now + Duration::from_millis(18);
        let text = draw(&QueryPanel::graph(&graph, later).labels(|_| "lookup"), 0);
        assert!(text.contains("lookup") && text.contains("18 ms") && !text.contains("secret"));
    }

    #[test]
    fn browser_does_not_touch_the_cache_or_need_debug_on_values_or_keys() {
        #[derive(PartialEq, Eq, Hash, Clone)]
        struct Key(u32);
        struct Payload;
        let mut cache = ResourceCache::<Key, Payload, Payload>::new(CachePolicy::default());
        let now = Instant::now();
        cache.insert(Key(3), Payload, now).unwrap();
        let stats = cache.stats();
        let at = now + Duration::from_millis(173);
        let text = draw(&QueryPanel::cache(&cache, &[Key(2), Key(3)], at), 1);
        assert!(text.contains("173 ms"));
        assert_eq!(cache.stats(), stats);
        assert_eq!(
            cache.info(&Key(3), at).unwrap().idle,
            Duration::from_millis(173)
        );
        assert!(cache.info(&Key(2), at).is_none());
    }

    #[test]
    fn route_guard_and_history_use_only_the_supplied_label() {
        let mut stack = RouteStack::new(
            Location::new("home", "secret state"),
            NonZeroUsize::new(5).unwrap(),
        );
        stack.push(Location::new("orders", "secret form"));
        let mut router = Router::new(stack);
        let _ = router.navigate(
            RouteAction::Push(Location::new("item/secret", "secret body")),
            |_, _| Guard::Confirm,
        );
        let text = draw(
            &RoutePanel::new(&router, |r| r.split('/').next().unwrap()),
            3,
        );
        assert!(text.contains("item") && text.contains("confirmation") && !text.contains("secret"));
        let mut stack = router.into_history();
        assert_eq!(stack.back_len(), 1);
        assert!(stack.back());
        assert_eq!(stack.forward_len(), 1);
        let text = draw(&RoutePanel::history(&stack, |r| r), 2);
        assert!(text.contains("Next  orders") && !text.contains("secret"));
    }

    #[test]
    fn paging_and_queue_counters_keep_payloads_out_of_the_screen() {
        let mut pages = PageLoader::<_, _, &str>::new(NonZeroUsize::new(3).unwrap());
        pages.reset(Page {
            items: vec!["secret row"],
            previous: Some("secret cursor"),
            next: None,
        });
        let job = pages.request(PageTarget::Before).unwrap();
        let text = draw(&pages, 1);
        assert!(text.contains("Before  loading") && !text.contains("secret"));
        let _ = pages.apply(job.finish(Err("secret failure")));
        let text = draw(&pages, 1);
        assert!(text.contains("Before  failed") && !text.contains("secret"));
        let counters = PacerStats {
            pending: 256,
            running: 4,
            throttled: 188,
            ..Default::default()
        };
        let text = draw(&counters, 0);
        assert!(text.contains("256 pending") && text.contains("188 throttled"));
    }

    #[test]
    fn failed_sync_shows_recovery_without_showing_the_local_or_remote_data() {
        let dir = tempfile::tempdir().unwrap();
        let doc = Document::json(JsonFile::new(dir.path().join("journal.json"), 1));
        let mut queue = SyncQueue::<String, String, &str>::load(&doc, 8, Retry::default()).unwrap();
        let now = Instant::now();
        queue
            .enqueue("secret key".into(), "secret message".into())
            .unwrap();
        let text = draw(&queue, 0);
        assert!(text.contains("dirty") && !text.contains("secret"));
        let Some(SyncWork::Save(save)) = queue.poll(now) else {
            panic!("save")
        };
        queue
            .apply::<()>(SyncReply::Saved(save.write()), now)
            .unwrap();
        let Some(SyncWork::Deliver(delivery)) = queue.poll(now) else {
            panic!("delivery")
        };
        let reply = delivery.finish(Err(SyncFailure::Conflict("secret explanation")));
        queue.apply::<()>(SyncReply::Delivered(reply), now).unwrap();
        let text = draw(&queue, 1);
        assert!(text.contains("conflict") && !text.contains("secret"));
        assert_eq!(queue.queue().len(), 1);
    }
}

#[cfg(feature = "data")]
#[test]
fn stores_compare_slots_without_polling_or_rendering_values() {
    use rstui_data::{SourceChange, Store, Subscription};
    let mut first = Store::new("private value");
    let mut watch = Subscription::default();
    let second = Store::new("another private value");
    let initial = [first.revision(), second.revision()];
    let labels = ["Orders", "Settings"];
    let text = draw(&StorePanel::new(&labels, &initial, &watch), 0);
    assert!(text.contains("unobserved"));
    assert!(watch.observed().is_none());
    watch.poll(initial);
    first.update(|_| {});
    first.update(|_| {});
    let replacement = Store::new("private value");
    let latest = [first.revision(), replacement.revision()];
    let panel = StorePanel::new(&labels, &latest, &watch);
    let text = draw(&panel, 0);
    assert!(text.contains("Orders  pending  +2"), "{text}");
    assert!(text.contains("Settings  replaced"));
    assert!(!text.contains("private value"));
    assert!(draw(&panel, 1).contains("replaced"));
    assert_eq!(
        watch.poll(latest.clone()),
        Some([SourceChange::Updated(2), SourceChange::Replaced])
    );
    assert!(draw(&StorePanel::new(&labels, &latest, &watch), 1).contains("Settings  current"));
    assert_eq!(watch.poll(latest), None);
    assert!(StorePanel::new(&[], &[], &Subscription::default()).is_empty());
}
