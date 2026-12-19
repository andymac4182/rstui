use super::*;
use crate::{Capture, Keymap};
use rstui_core::{Buffer, Widget};

const SAVE: Action = Action::Custom("edit.save");
const AREA: Rect = Rect::new(5, 3, 80, 10);

fn maps() -> Keymaps {
    let mut maps = Keymaps::from_maps(vec![
        Keymap::new("test")
            .bound_in("input", SAVE, &["ctrl+s"])
            .bound(SAVE, &["s"])
            .bound(Action::Quit, &["q"])
            .bound(Action::Help, &["g h"]),
    ]);
    maps.register_context("input", Capture::Text);
    maps
}
fn press(p: &mut ShortcutPreferences, m: &mut Keymaps, codes: &[KeyCode]) -> PreferenceChange {
    let mut result = PreferenceChange::Ignored;
    for &c in codes {
        result = p.handle(c.into(), m, AREA)
    }
    result
}
#[test]
fn replace_add_cancel_and_disable_global_without_rewriting_text_binding() {
    use KeyCode::*;
    let mut m = maps();
    let mut p = ShortcutPreferences::new(&m);
    assert_eq!(p.selected(), Some((None, SAVE)));
    assert_eq!(
        press(&mut p, &mut m, &[Enter, Char('q'), Enter]),
        PreferenceChange::Conflict(BindingConflict::Exact(Action::Quit))
    );
    assert_eq!(
        press(&mut p, &mut m, &[Backspace, Char('g'), Enter]),
        PreferenceChange::Conflict(BindingConflict::Longer(Action::Help))
    );
    assert_eq!(press(&mut p, &mut m, &[Esc]), PreferenceChange::Changed);
    assert_eq!(m.overrides().len(), 0);
    assert_eq!(
        press(&mut p, &mut m, &[Enter, F(4), Enter]),
        PreferenceChange::Saved(SAVE)
    );
    assert_eq!(
        press(&mut p, &mut m, &[Char(' '), F(4), Enter]),
        PreferenceChange::Conflict(BindingConflict::Exact(SAVE))
    );
    assert_eq!(
        press(&mut p, &mut m, &[Backspace, F(5), Enter]),
        PreferenceChange::Saved(SAVE)
    );
    assert_eq!(m.override_for(None, SAVE), Some("f4,f5"));
    for key in [F(4), F(5)] {
        assert_eq!(m.resolve(&key.into(), 1), Some(SAVE))
    }
    assert_eq!(
        press(&mut p, &mut m, &[Delete, Enter]),
        PreferenceChange::Saved(SAVE)
    );
    assert_eq!(m.resolve(&F(4).into(), 2), None);
    assert_eq!(
        press(&mut p, &mut m, &[Backspace]),
        PreferenceChange::Saved(SAVE)
    );
    assert_eq!(m.resolve(&KeyEvent::char('s'), 3), Some(SAVE));
    m.set_context("input");
    assert_eq!(
        m.resolve(&KeyEvent::new(Char('s'), KeyModifiers::CONTROL), 4),
        Some(SAVE)
    );
}
#[test]
fn scoped_edits_global_edits_and_reset_remain_independent() {
    use KeyCode::*;
    let mut m = maps();
    m.set_override(SAVE, "f6");
    m.set_context("input");
    let mut p = ShortcutPreferences::new(&m);
    assert_eq!(p.len(), 1);
    assert_eq!(p.selected(), Some((Some("input"), SAVE)));
    assert_eq!(
        press(&mut p, &mut m, &[Enter, F(8), Enter]),
        PreferenceChange::Saved(SAVE)
    );
    assert_eq!(m.scoped_overrides().next(), Some(("input", SAVE, "f8")));
    assert_eq!(m.resolve(&F(8).into(), 0), Some(SAVE));
    assert_eq!(m.resolve(&F(6).into(), 0), None);
    assert!(!m.set_override_in("missing", SAVE, "f9"));
    assert!(!m.set_override_in("input", SAVE, "f7,not-a-key"));
    assert_eq!(m.override_for(Some("input"), SAVE), Some("f8"));
    m.set_context(None);
    assert_eq!(m.resolve(&F(6).into(), 0), Some(SAVE));
    assert_eq!(m.resolve(&F(8).into(), 0), None);
    m.clear_overrides();
    assert_eq!(m.scoped_overrides().len() + m.overrides().len(), 0);
}
#[test]
fn literal_input_and_event_types_are_respected() {
    use KeyCode::*;
    let mut m = maps();
    let mut p = ShortcutPreferences::new(&m).track_releases(2);
    p.handle_event(&Event::Key(Enter.into()), 0, &mut m, AREA);
    let mut key = KeyEvent::char('v');
    key.kind = KeyEventKind::Repeat;
    p.handle_event(&Event::Key(key), 2, &mut m, AREA);
    assert!(p.recording().unwrap().sequence().is_empty());
    assert_eq!(p.held().pressed().len(), 1);
    p.handle_event(&Event::FocusLost, 3, &mut m, AREA);
    assert!(p.held().pressed().is_empty());
    p.handle(
        KeyEvent::new(Char('v'), KeyModifiers::CONTROL),
        &mut m,
        AREA,
    );
    assert_eq!(
        press(&mut p, &mut m, &[Enter, Enter]),
        PreferenceChange::Saved(SAVE)
    );
    assert_eq!(m.resolve(&Enter.into(), 0), Some(SAVE));
}
#[test]
fn filtering_scrolling_mouse_and_empty_viewports() {
    use KeyCode::*;
    let mut m = Keymaps::new();
    let mut p = ShortcutPreferences::new(&m);
    let count = p.len();
    press(&mut p, &mut m, &[End, Enter, F(7), Enter]);
    assert_eq!(p.hit_test(AREA, Position::new(7, 11)), Some(count - 1));
    assert_eq!(p.hit_test(AREA, Position::new(7, 12)), None);
    press(&mut p, &mut m, &[Tab]);
    assert_eq!(p.len(), 1);
    press(
        &mut p,
        &mut m,
        &[
            Esc,
            Char('/'),
            Char('H'),
            Char('E'),
            Char('L'),
            Char('P'),
            Enter,
        ],
    );
    assert_eq!(p.selected(), Some((None, Action::Help)));
    assert_eq!(p.len(), 1);
    assert_eq!(
        press(&mut p, &mut m, &[F(2)]),
        PreferenceChange::Profile("Vim")
    );
    assert_eq!(p.selected(), Some((None, Action::Help)));
    for w in 0..=22 {
        for h in 0..=5 {
            let area = Rect::new(4, 5, w, h);
            let mut b = Buffer::empty(area);
            for filter in ["", "app.help", "no results"] {
                p.set_filter(filter);
                (&p).render(area, &mut b);
                p.record(false);
                (&p).render(area, &mut b);
            }
        }
    }
    assert!(p.is_empty());
    assert!(!p.select(0));
    assert!(!p.record(true));
    press(&mut p, &mut m, &[Esc]);
    assert_eq!(p.len(), count);
    assert_eq!(press(&mut p, &mut m, &[Esc]), PreferenceChange::Close);
}

#[test]
fn refresh_groups_nonadjacent_actions_and_replaces_old_scope_labels() {
    let source = Keymap::new("Test")
        .bound(Action::Help, &["a"])
        .bound_in("editor", Action::Help, &["π"])
        .bound(Action::Goto(12), &["g 1 2"])
        .bound_in("editor", Action::Quit, &["esc"])
        .bound(Action::Help, &["x", "y"])
        .bound_in("editor", Action::Help, &["j"]);
    let mut maps = Keymaps::from_maps(vec![source]);
    maps.set_context("editor");
    let mut view = ShortcutPreferences::new(&maps);
    let label = |panel: &ShortcutPreferences, i: usize| {
        panel.labels[panel.rows[panel.visible[i]].keys.clone()].to_string()
    };
    assert_eq!(view.len(), 4);
    assert_eq!(label(&view, 0), "π / J");
    assert_eq!(label(&view, 2), "A / X / Y");
    view.set_filter("goto.12");
    assert_eq!(view.selected(), Some((None, Action::Goto(12))));
    maps.register_context("editor", Capture::Text);
    view.refresh(&maps);
    assert!(view.is_empty());
    view.set_filter("");
    assert_eq!(view.len(), 2);
    assert!(maps.set_override_in("editor", Action::Help, "none"));
    maps.set_override(Action::Help, "b");
    view.refresh(&maps);
    assert!(view.rows[view.visible[0]].modified);
    assert!(label(&view, 0).is_empty());
    maps.pop_context();
    view.refresh(&maps);
    assert_eq!(view.len(), 2);
    assert!(view.rows[view.visible[0]].modified);
    assert_eq!(label(&view, 0), "B");
    maps.clear_overrides();
    view.refresh(&maps);
    assert!(!view.rows[view.visible[0]].modified);
    assert_eq!(label(&view, 0), "A / X / Y");
}

#[test]
fn focus_names_clones_and_edits_keep_exact_live_labels() {
    fn keys(panel: &ShortcutPreferences) -> Vec<(&str, &str, bool)> {
        panel
            .visible
            .iter()
            .map(|&id| {
                let r = &panel.rows[id];
                (
                    &panel.labels[r.label.clone()],
                    &panel.labels[r.keys.clone()],
                    r.modified,
                )
            })
            .collect()
    }
    let profile = |key: &str| {
        Keymap::new("Editor")
            .bound(Action::Help, &[key])
            .bound_in("text", Action::Help, &["b"])
    };
    let mut first = Keymaps::from_maps(vec![profile("a"), profile("z")]);
    let mut second = first.clone();
    let mut view = ShortcutPreferences::new(&first);
    for step in 0..120 {
        let maps = if step % 3 == 0 {
            &mut second
        } else {
            &mut first
        };
        match step % 11 {
            0 => {
                maps.cycle();
            }
            1 => maps.set_context("text"),
            2 => maps.register_context("text", Capture::Text),
            3 => maps.register_context("text", Capture::Layer),
            4 => maps.set_override(Action::Help, "j"),
            5 => maps.set_context(None),
            6 => {
                maps.set_override_in("text", Action::Help, "x y");
            }
            7 => maps.clear_overrides(),
            8 => maps.bind_in("other", Action::Quit, "z"),
            9 => maps.push_context("other"),
            _ => {
                maps.pop_context();
            }
        }
        view.refresh(maps);
        let fresh = ShortcutPreferences::new(maps);
        assert_eq!(keys(&view), keys(&fresh), "step {step}");
        view.set_filter("xyz");
        assert!(view.is_empty());
        view.set_filter("");
    }
}
