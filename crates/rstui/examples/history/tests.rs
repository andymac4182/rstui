//! Exercise the same reducer using the synchronous executor.
use super::*;

fn key(h: &mut Harness<History>, code: KeyCode) {
    h.handle(KeyEvent::from_code(code).into());
}
fn sequence(h: &Harness<History>) -> i64 {
    h.app().rows.pages().get(h.app().selected).unwrap().sequence
}

#[test]
fn bounded_paging_stays_anchored_then_reaches_both_ends() -> Result<(), DataError> {
    use KeyCode::*;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("history.db");
    store::prepare(&path)?;
    let mut h = Harness::new(History::new(path, 24), 100, 24);
    let last = sequence(&h);
    assert_eq!(last, 12_286);
    key(&mut h, Char('['));
    assert_eq!(h.app().rows.pages().len(), PAGE * 2);
    assert_eq!(sequence(&h), last);
    for _ in 0..240 {
        key(&mut h, PageUp);
        assert!(h.app().rows.pages().len() <= WINDOW * PAGE);
    }
    assert_eq!(sequence(&h), 1);
    key(&mut h, Char(']'));
    assert!(sequence(&h) > 1);
    for _ in 0..240 {
        key(&mut h, PageDown);
    }
    assert_eq!(sequence(&h), last);
    key(&mut h, Right);
    assert_eq!(sequence(&h), last + 1);
    key(&mut h, Left);
    assert_eq!(sequence(&h), last);
    h.resize(1, 1);
    key(&mut h, PageUp);
    key(&mut h, Enter);
    h.resize(400, 120);
    assert!(h.snapshot().contains("Write a message"));
    Ok(())
}

#[test]
fn post_is_saved_in_the_right_channel_once_across_restarts() -> Result<(), DataError> {
    use KeyCode::*;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("history.db");
    store::prepare(&path)?;
    let open = || Harness::new(History::new(path.clone(), 24), 120, 24);
    let mut h = open();
    key(&mut h, Right);
    key(&mut h, Enter);
    h.handle(Event::Paste("Hello\n日本".into()));
    key(&mut h, Enter);
    assert!(h.snapshot().contains("Hello日本"));
    assert_eq!(sequence(&h), 12_289);
    key(&mut h, Char('q'));
    assert!(!h.is_running());
    store::prepare(&path)?;
    let mut h = open();
    assert!(!h.snapshot().contains("Hello日本"));
    key(&mut h, Right);
    assert!(h.snapshot().contains("Hello日本"));
    assert_eq!(sequence(&h), 12_289);
    Ok(())
}

#[test]
fn send_failure_preserves_draft_for_retry() -> Result<(), DataError> {
    use KeyCode::*;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("missing/history.db");
    let mut h = Harness::new(History::new(path.clone(), 24), 100, 24);
    assert!(h.snapshot().contains("Read failed"));
    key(&mut h, Enter);
    h.handle(Event::Paste("Keep this draft".into()));
    key(&mut h, Enter);
    assert!(h.snapshot().contains("Save failed"));
    assert_eq!(h.app().draft.value(), "Keep this draft");
    std::fs::create_dir(path.parent().unwrap())?;
    store::prepare(&path)?;
    key(&mut h, Enter);
    assert!(!h.app().composing);
    assert!(h.snapshot().contains("Keep this draft"));
    Ok(())
}
