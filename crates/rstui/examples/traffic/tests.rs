use super::*;

fn press(app: &mut Harness<Traffic>, code: KeyCode) {
    app.handle(KeyEvent::from_code(code).into());
}

#[test]
fn nested_folds_and_column_choices_survive_restart() -> Result<(), DataError> {
    use KeyCode::*;
    let root = tempfile::tempdir()?;
    let file = JsonFile::new(root.path().join("session.json"), 1);
    let mut h = Harness::new(Traffic::open(file.clone())?, 400, 120);
    assert_eq!(h.app().display.len(), 10_024);
    assert!(h.snapshot().contains("Americas (2500)"));
    press(&mut h, Down);
    press(&mut h, Enter);
    assert_eq!(h.app().display.len(), 9_524);
    press(&mut h, Home);
    press(&mut h, Enter);
    assert_eq!(h.app().display.len(), 7_519);
    assert!(
        h.app()
            .groups
            .header(source::FIRST_REGION)
            .unwrap()
            .collapsed
    );
    for key in [
        Right,
        Right,
        Char('+'),
        Char(']'),
        Char('p'),
        Char('s'),
        Char('q'),
    ] {
        press(&mut h, key);
    }
    assert!(!h.is_running());
    let mut again = Harness::new(Traffic::open(file)?, 400, 120);
    assert_eq!(again.app().display.len(), 7_519);
    let column = again.app().display.columns.at(0).unwrap();
    assert_eq!(
        (column.id, column.pin(), column.width()),
        (source::CHANNEL, Pin::Start, 22)
    );
    assert_eq!(again.app().sort, h.app().sort);
    assert_eq!(again.app().groups.collapsed().count(), 2);
    press(&mut again, Char('h'));
    assert!(
        again
            .app()
            .display
            .columns
            .position(source::CHANNEL)
            .is_none()
    );
    press(&mut again, Char('r'));
    assert_eq!(again.app().display.len(), 10_024);
    assert!(again.app().sort.is_empty());
    assert_eq!(again.app().display.active(), Some((0, 0)));
    Ok(())
}

#[test]
fn conflict_keeps_layout_open_and_small_areas_are_safe() -> Result<(), DataError> {
    let root = tempfile::tempdir()?;
    let file = JsonFile::new(root.path().join("session.json"), 1);
    let mut h = Harness::new(Traffic::open(file.clone())?, 1, 1);
    press(&mut h, KeyCode::Enter);
    file.save(&Preferences::default())?;
    press(&mut h, KeyCode::Char('q'));
    assert!(h.app().failed && h.is_running());
    press(&mut h, KeyCode::Esc);
    assert!(!h.is_running());
    assert!(file.load::<Preferences>()?.unwrap().collapsed.is_empty());
    Ok(())
}
