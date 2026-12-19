//! Exercise edits through the same reducer used by the terminal.
use super::*;
use model::Source;
use std::path::Path;

fn config(path: &Path) -> Config {
    Config {
        cache: None,
        storage: Document::json(JsonFile::new(path, 1)),
        source: Source::Demo,
    }
}
fn open(config: Config) -> Harness<Inbox> {
    Harness::new(Inbox::new(config, Size::new(160, 45)), 160, 45)
}
fn press(h: &mut Harness<Inbox>, code: KeyCode) {
    h.handle(KeyEvent::from_code(code).into())
}

#[test]
fn jump_filter_edit_and_reopen() {
    use KeyCode::*;
    let dir = tempfile::tempdir().unwrap();
    let config = config(&dir.path().join("profile.json"));
    let mut h = open(config.clone());
    assert!(h.snapshot().contains("10000 / 10000"));
    assert!(!h.snapshot().contains("MESSAGE PREVIEW"));
    for width in [250, 284, 400] {
        h.resize(width, 120);
        let snapshot = h.snapshot();
        assert!(snapshot.contains("MESSAGE PREVIEW"));
        assert!(snapshot.contains("The stream catches up after reconnecting."));
        assert!(snapshot.contains("REPLIES"));
    }
    h.resize(160, 45);
    assert!(!h.snapshot().contains("MESSAGE PREVIEW"));
    press(&mut h, Char('g'));
    h.handle(Event::Paste("team-8921".into()));
    assert_eq!(h.app().jump.len(), 1);
    press(&mut h, Enter);
    assert_eq!(h.app().selected(), Some(8922));
    press(&mut h, Char(' '));
    press(&mut h, Char('n'));
    h.handle(Event::Paste("a".repeat(241)));
    press(&mut h, Enter);
    assert!(h.app().form.first_error().is_some());
    assert_eq!(h.app().resource().value.unwrap().note(8922), "");
    press(&mut h, Backspace);
    press(&mut h, Enter);
    assert_eq!(h.app().resource().value.unwrap().note(8922).len(), 240);
    press(&mut h, Char('s'));
    assert_eq!(h.app().selected(), Some(8922));
    press(&mut h, Char('/'));
    h.handle(Event::Paste("team-8921".into()));
    assert!(h.snapshot().contains("1 / 10000"));
    press(&mut h, Esc);
    h.resize(1, 1);
    h.resize(0, 0);
    h.resize(400, 120);
    assert!(h.snapshot().contains("#team-8921"));
    press(&mut h, Char('q'));
    let h = open(config);
    assert_eq!(h.app().selected(), Some(8922));
    assert!(h.app().resource().value.unwrap().is_starred(8922));
    assert_eq!(h.app().resource().value.unwrap().note(8922).len(), 240);
}

#[test]
fn corrupt_state_can_be_repaired_and_retried_without_data_loss() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved.json");
    std::fs::write(&path, b"{").unwrap();
    let mut h = open(config(&path));
    assert!(h.app().resource().error.is_some());
    assert!(h.snapshot().contains("Failed"));
    press(&mut h, KeyCode::Char(' '));
    assert_eq!(std::fs::read(&path).unwrap(), b"{");
    std::fs::write(
        &path,
        br##"{"version":1,"value":{"selected":42,"starred":[],"notes":{}}}"##,
    )
    .unwrap();
    press(&mut h, KeyCode::Char('r'));
    assert_eq!(h.app().selected(), Some(42));
}

#[test]
fn save_failure_rolls_back_and_leaves_draft_available() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings");
    let mut h = open(config(&path));
    // Replacing a directory with the temporary file must fail.
    std::fs::create_dir(&path).unwrap();
    press(&mut h, KeyCode::Char(' '));
    assert!(h.app().resource().error.is_some());
    assert!(!h.app().resource().value.unwrap().is_starred(1));
    press(&mut h, KeyCode::Char('n'));
    h.handle(Event::Paste("draft".into()));
    press(&mut h, KeyCode::Enter);
    assert!(h.app().mode == Mode::Note(1));
    assert_eq!(h.app().text.value(), "draft");
    assert_eq!(h.app().resource().value.unwrap().note(1), "");
    assert!(h.app().form.submit_error().is_some());
}

#[test]
fn source_validation_reload_failure_and_mouse_navigation() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    std::fs::write(&source,br##"[{"id":8,"room":"#docs","subject":"First"},{"id":11,"room":"#eng","subject":"Second"}]"##).unwrap();
    let mut cfg = config(&dir.path().join("ui"));
    cfg.source = Source::File(source.clone());
    let mut h = open(cfg);
    assert_eq!(h.app().selected(), Some(8));
    h.handle(Event::Mouse(MouseEvent::new(
        MouseEventKind::Down(MouseButton::Left),
        Position::new(6, 4),
        KeyModifiers::NONE,
    )));
    assert_eq!(h.app().selected(), Some(11));
    std::fs::write(
        &source,
        br##"[{"id":8,"room":"a","subject":"x"},{"id":8,"room":"b","subject":"y"}]"##,
    )
    .unwrap();
    press(&mut h, KeyCode::Char('r'));
    assert!(h.app().resource().error.is_some());
    assert!(h.snapshot().contains("Using cached data"));
    assert_eq!(h.app().selected(), Some(11));
}

#[cfg(feature = "sqlite")]
#[test]
fn two_open_inboxes_do_not_clobber_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        source: Source::Demo,
        cache: None,
        storage: Document::sqlite(dir.path().join("example.db"), "inbox", "preferences", 1)
            .unwrap(),
    };
    let mut a = open(cfg.clone());
    let mut b = open(cfg);
    press(&mut a, KeyCode::Char(' '));
    press(&mut b, KeyCode::Down);
    press(&mut b, KeyCode::Char(' '));
    assert!(matches!(
        b.app().resource().error,
        Some(DataError::Conflict)
    ));
    assert!(!b.app().resource().value.unwrap().is_starred(2));
    press(&mut b, KeyCode::Char('r'));
    assert!(b.app().resource().value.unwrap().is_starred(1));
}

#[test]
fn reload_while_a_save_is_pending_shares_the_write() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(&dir.path().join("ui.json"));
    let h = open(config.clone());
    let board = h.app().resource().value.unwrap().clone();
    let mut app = Inbox::new(config, Size::new(160, 45));
    app.data.insert((), board, Instant::now()).unwrap();
    app.layout = Some(app.resource().value.unwrap().schema());
    app.reproject(Some(1));
    let _pending = app.key(KeyCode::Char(' '));
    assert!(app.resource().saving);
    let _reload = app.key(KeyCode::Char('r'));
    assert!(app.resource().saving);
    assert_eq!(app.data.stats().shared, 1);
    assert!(app.resource().value.unwrap().is_starred(1));
}

#[test]
fn failed_refresh_cannot_overwrite_damaged_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ui.json");
    let mut h = open(config(&path));
    press(&mut h, KeyCode::Char(' '));
    std::fs::write(&path, "damaged").unwrap();
    press(&mut h, KeyCode::Char('r'));
    press(&mut h, KeyCode::Char(' '));
    assert!(matches!(
        h.app().resource().error,
        Some(DataError::Conflict)
    ));
    assert!(h.app().resource().value.unwrap().is_starred(1));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "damaged");
}

#[test]
fn saved_feed_opens_before_refresh_and_preserves_local_edits_offline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("feed.json");
    let cached = dir.path().join("cache.json");
    let live = br##"[{"id":7,"room":"#rust","subject":"First"}]"##;
    std::fs::write(&path, live).unwrap();
    let mut cfg = config(&dir.path().join("state.json"));
    let cache = Document::json(JsonFile::new(&cached, 1));
    cfg.source = Source::File(path.clone());
    cfg.cache = Some(cache.clone());
    let mut h = open(cfg.clone());
    assert!(h.app().cache_warning.is_empty());
    assert!(h.snapshot().contains("First"));
    press(&mut h, KeyCode::Char('n'));
    h.handle(Event::Paste("my private note".into()));
    press(&mut h, KeyCode::Enter);
    let feed = std::fs::read_to_string(&cached).unwrap();
    assert!(!feed.contains("private") && !feed.contains("starred"));
    assert_eq!(std::fs::read(&path).unwrap(), live);

    std::fs::remove_file(&path).unwrap();
    let mut pending = Inbox::new(cfg.clone(), Size::new(160, 45));
    let _refresh = pending.restored(cfg.restore(&cache));
    assert_eq!(pending.selected(), Some(7));
    assert!(pending.resource().refreshing());
    let mut h = open(cfg.clone());
    assert!(h.snapshot().contains("Using cached data"));
    assert_eq!(h.app().selected(), Some(7));
    assert_eq!(h.app().resource().value.unwrap().note(7), "my private note");
    press(&mut h, KeyCode::Char(' '));
    assert!(h.app().resource().value.unwrap().is_starred(7));
    assert!(h.snapshot().contains("Offline feed"));
    assert_eq!(std::fs::read_to_string(&cached).unwrap(), feed);
    let mut offline = cfg.clone();
    offline.cache = None;
    offline.source = Source::Offline(cache.read_only());
    let reopened = open(offline.clone());
    assert!(reopened.snapshot().contains("Offline feed"));
    assert!(reopened.app().resource().value.unwrap().is_starred(7));
    std::fs::write(path, br##"[{"id":7,"room":"#rust","subject":"Second"}]"##).unwrap();
    press(&mut h, KeyCode::Char('r'));
    assert!(h.snapshot().contains("Second"));
    assert!(open(offline).snapshot().contains("Second"));
}

#[test]
fn damaged_feed_cache_never_replaces_or_prevents_live_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.json");
    let feed = dir.path().join("rooms");
    std::fs::write(
        &feed,
        br##"[{"id":1,"room":"#work","subject":"Still available"}]"##,
    )
    .unwrap();
    std::fs::write(&path, "damaged").unwrap();
    let mut cfg = config(&dir.path().join("state.json"));
    cfg.source = Source::File(feed);
    cfg.cache = Some(Document::json(JsonFile::new(&path, 1)));
    let h = open(cfg);
    assert!(!h.app().cache_warning.is_empty());
    assert!(h.snapshot().contains("Still available"));
    assert!(h.app().resource().error.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "damaged");
}

#[test]
fn json_lines_rejects_partial_updates_and_preserves_selection() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("issues.jsonl");
    std::fs::write(
        &input,
        r##"{"id":8,"room":"#backend","subject":"Review schema"}
{"id":9,"room":"#ux","subject":"Select a theme"}"##,
    )
    .unwrap();
    let mut cfg = config(&dir.path().join("state.json"));
    cfg.source = Source::File(input.clone());
    let mut h = open(cfg);
    press(&mut h, KeyCode::Down);
    assert_eq!(h.app().selected(), Some(9));
    std::fs::write(
        &input,
        r##"{"id":12,"room":"#ui","subject":"Half import"}
unfinished"##,
    )
    .unwrap();
    press(&mut h, KeyCode::Char('r'));
    assert!(h.app().resource().error.is_some());
    assert_eq!(h.app().selected(), Some(9));
    assert!(h.snapshot().contains("Select a theme"));
}

#[test]
fn focused_refresh_preserves_selection_and_detects_external_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("feed.json");
    let cached = dir.path().join("cache.json");
    std::fs::write(&path, br##"[{"id":7,"room":"#rust","subject":"Old"}]"##).unwrap();
    let mut cfg = config(&dir.path().join("prefs.json"));
    cfg.source = Source::File(path.clone());
    cfg.cache = Some(Document::json(JsonFile::new(&cached, 1)));
    let mut app = Inbox::new(cfg.clone(), Size::new(160, 45));
    let every = Duration::from_secs(20);
    app.observer = Some(QueryObserver::new(()).every(every));
    let mut h = Harness::new(app, 160, 45);
    let first = h.app().resource().value.unwrap().catalog.clone();
    let mut second = open(cfg);
    press(&mut second, KeyCode::Char(' '));
    h.tick();
    let board = h.app().resource().value.unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &board.catalog));
    assert!(board.next_cache.is_none(), "unchanged snapshot rewritten");
    assert!(board.is_starred(7));
    assert_eq!(h.app().tick_rate(), Some(every));

    h.handle(Event::FocusLost);
    assert_eq!(h.app().tick_rate(), None);
    std::fs::write(path,br##"[{"id":8,"room":"#new","subject":"More"},{"id":7,"room":"#rust","subject":"Latest"}]"##).unwrap();
    h.tick();
    assert!(h.snapshot().contains("Old"));
    h.handle(Event::FocusGained);
    assert!(
        h.snapshot().contains("Old"),
        "fresh value should not reload on focus"
    );
    press(&mut h, KeyCode::Char('n'));
    assert_eq!(h.app().tick_rate(), None);
    h.handle(Event::Paste("keep this draft".into()));
    h.tick();
    assert_eq!(h.app().text.value(), "keep this draft");
    press(&mut h, KeyCode::Esc);
    h.tick();
    assert!(h.snapshot().contains("Latest"));
    assert_eq!(h.app().selected(), Some(7));
    assert!(std::fs::read_to_string(cached).unwrap().contains("Latest"));
}

#[test]
fn editing_supersedes_a_pending_read_and_ignores_its_result() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir.path().join("prefs.json"));
    let source = open(cfg.clone());
    let board = source.app().resource().value.unwrap().clone();
    for key in [KeyCode::Char('n'), KeyCode::Char(' ')] {
        let mut app = Inbox::new(cfg.clone(), Size::new(160, 45));
        app.data.insert((), board.clone(), Instant::now()).unwrap();
        app.show_board(Some(7));
        let attempt = app
            .data
            .request((), Instant::now(), Fetch::Refresh)
            .unwrap()
            .unwrap();
        let _work = app.key(key);
        assert!(attempt.cancellation().cancelled());
        app.loaded(attempt.finish(Ok(board.clone())));
        if key == KeyCode::Char('n') {
            assert!(app.mode == Mode::Note(7));
        } else {
            assert!(app.resource().saving && app.resource().value.unwrap().is_starred(7));
        }
    }
}

#[test]
fn inspect_reload_and_dismiss_preserve_navigation_across_resizes() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = open(config(&dir.path().join("prefs.json")));
    press(&mut h, KeyCode::Down);
    let selected = h.app().selected();
    press(&mut h, KeyCode::Char('i'));
    assert!(h.snapshot().contains("QUERY INSPECTOR"));
    assert!(h.snapshot().contains("Generated feed"));
    assert!(h.snapshot().contains("10000"));
    press(&mut h, KeyCode::Char('r'));
    assert!(h.snapshot().contains("2 loads"));
    for (w, hgt) in [(14, 6), (1, 1), (80, 24), (400, 120)] {
        h.resize(w, hgt);
    }
    press(&mut h, KeyCode::Esc);
    assert!(!h.snapshot().contains("QUERY INSPECTOR"));
    assert_eq!(h.app().selected(), selected);
}
