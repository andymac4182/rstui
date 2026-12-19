use super::*;
use crate::{FrameSample, PerfSession};
use rstui_core::{
    Buffer, Cell, Color, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
    MouseEvent, MouseEventKind, Position, Rect, Widget,
};
use rstui_widgets::LogLevel;

fn press(code: KeyCode) -> Event {
    Event::Key(KeyEvent::from_code(code))
}
fn mouse(kind: MouseEventKind, pos: Position) -> Event {
    Event::Mouse(MouseEvent::new(kind, pos, KeyModifiers::NONE))
}
fn data(i: u64) -> Diagnostic {
    let mut e = if i % 3 == 0 {
        Diagnostic::new(LogLevel::Warn, "Queue", "retry").here()
    } else if i % 3 == 1 {
        Diagnostic::new(LogLevel::Info, "Sync", "done")
    } else {
        Diagnostic::new(LogLevel::Error, "Jobs", "Δ timeout")
    };
    e.correlation = Some(i);
    e
}

#[test]
fn filtered_ring_matches_scan_through_wraparound_pause_and_clear() {
    for capacity in [0, 1, 2, 15, 193] {
        let mut events = EventLog::with_capacity(capacity);
        let mut retained = std::collections::VecDeque::new();
        let mut seq = 0;
        for i in 0..3000 {
            let paused = i % 13 == 0;
            events.set_paused(paused);
            if i % 61 == 0 {
                events.set_filter(
                    [
                        LogLevel::Trace,
                        LogLevel::Info,
                        LogLevel::Warn,
                        LogLevel::Error,
                    ][i % 4],
                    ["", "quEUE", "Δ", "tiME", "donE", "none", "s", ""][i / 19 % 8],
                );
            }
            if i % 443 == 0 {
                events.clear();
                retained.clear();
            }
            let entry = data(i as u64);
            let id = events.record(entry);
            if paused || capacity == 0 {
                assert_eq!(id, None);
            } else {
                seq += 1;
                assert_eq!(id, Some(seq));
                retained.push_back((seq, entry));
                if retained.len() > capacity {
                    let (old, _) = retained.pop_front().unwrap();
                    assert!(events.event(old).is_none());
                    assert!(events.locate(old).is_none());
                }
            }
            assert_eq!(events.retained(), retained.len());
            let (minimum, query) = events.filter();
            let mut matches = 0;
            for &(id, e) in &retained {
                assert_eq!(events.event(id), Some(&e));
                let visible = e.severity >= minimum
                    && [e.target, e.name]
                        .iter()
                        .any(|s| s.to_ascii_lowercase().contains(&query.to_ascii_lowercase()));
                if visible {
                    assert_eq!(events.key(matches), id);
                    assert_eq!(events.locate(id), Some(matches));
                    matches += 1;
                } else {
                    assert!(events.locate(id).is_none());
                }
            }
            assert_eq!(events.len(), matches);
        }
    }
}

#[test]
fn pinned_identity_never_activates_a_replacement_after_filter_or_eviction() {
    let area = Rect::new(0, 0, 100, 16);
    let mut events = EventLog::with_capacity(4);
    for i in 0..4 {
        events.record(data(i));
    }
    let mut state = InspectorState::default();
    assert_eq!(
        Inspector::new(&[&events], &state).selection().unwrap().key,
        4
    );
    state.handle(&[&events], area, &press(KeyCode::Home));
    let source = Inspector::new(&[&events], &state).source().unwrap();
    assert!(source.file.ends_with("tests.rs") && source.line > 0);
    assert_eq!(
        state.handle(&[&events], area, &press(KeyCode::Char('o'))),
        InspectorAction::Source(source)
    );
    events.set_filter(LogLevel::Error, "jobs");
    assert_eq!(
        state.handle(&[&events], area, &press(KeyCode::Enter)),
        InspectorAction::Ignored
    );
    assert_eq!(Inspector::new(&[&events], &state).selection(), None);
    events.set_filter(LogLevel::Trace, "");
    assert_eq!(
        Inspector::new(&[&events], &state).selection().unwrap().key,
        1
    );
    events.record(data(4));
    assert_eq!(Inspector::new(&[&events], &state).selection(), None);
    assert_eq!(
        state.handle(&[&events], area, &press(KeyCode::Enter)),
        InspectorAction::Ignored
    );
    state.handle(&[&events], area, &press(KeyCode::End));
    events.record(data(5));
    assert_eq!(
        Inspector::new(&[&events], &state).selection().unwrap().key,
        6
    );
}

struct Large<'a>(&'a str);
impl InspectorPanel for Large<'_> {
    fn title(&self) -> &str {
        self.0
    }
    fn len(&self) -> usize {
        1_000_000
    }
    fn row(&self, i: usize, row: &mut InspectorRow<'_>) {
        row.write(i);
    }
    fn details(&self, i: usize, fields: &mut InspectorFields<'_>) {
        for k in 0..32 {
            fields.field("data", format_args!("{i}.{k}"));
        }
    }
}

#[test]
fn scroll_clips_fields_and_only_requests_the_visible_slice() {
    let area = Rect::new(4, 6, 110, 10);
    let panels: &[&dyn InspectorPanel] = &[&Large("Customers")];
    let mut state = InspectorState::default();
    state.handle(panels, area, &press(KeyCode::End));
    assert_eq!(
        Inspector::new(panels, &state).visible(area),
        999_992..1_000_000
    );
    state.handle(panels, area, &press(KeyCode::PageUp));
    assert_eq!(
        Inspector::new(panels, &state).selection().unwrap().row,
        999_991
    );
    let region = Inspector::new(panels, &state).regions(area);
    state.handle(
        panels,
        area,
        &mouse(
            MouseEventKind::Down(MouseButton::Left),
            region.details.position(),
        ),
    );
    state.handle(panels, area, &press(KeyCode::End));
    assert_eq!(state.detail, 24);
    let mut buf = Buffer::empty(area);
    Inspector::new(panels, &state).render(area, &mut buf);
    let last: String = buf
        .row_slice(
            region.details.bottom() - 1,
            region.details.x..region.details.right(),
        )
        .iter()
        .map(|c| c.symbol)
        .collect();
    assert!(last.contains("999991.31"), "{last}");
    state.handle(panels, area, &press(KeyCode::Char('d')));
    state.handle(panels, area, &press(KeyCode::Down));
    assert_eq!(state.detail, 0);
    assert_eq!(
        Inspector::new(panels, &state).selection().unwrap().row,
        999992
    );
}

#[test]
fn tab_window_hit_targets_match_visible_text_and_previous_next_work_at_scale() {
    let panel = Large("X");
    let panels: Vec<&dyn InspectorPanel> = vec![&panel; 5000];
    let mut state = InspectorState::default();
    let area = Rect::new(3, 2, 27, 14);
    state.handle(&panels, area, &press(KeyCode::Left));
    assert_eq!(state.settings().tab, 4999);
    let view = Inspector::new(&panels, &state);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let mut tabs = vec![];
    for x in area.x..area.right() {
        let p = Position::new(x, area.y);
        let cell = buf.get(p).unwrap();
        if cell.symbol == 'X' {
            let Some(InspectorHit::Tab(id)) = view.hit_test(area, p) else {
                panic!("missing tab")
            };
            tabs.push((id, p));
            assert_eq!(cell.bg == Color::Cyan, id == 4999);
        }
    }
    assert_eq!(tabs.last().unwrap().0, 4999);
    assert!(tabs.len() > 1);
    let (clicked, pos) = tabs[0];
    state.handle(
        &panels,
        area,
        &mouse(MouseEventKind::Down(MouseButton::Left), pos),
    );
    assert_eq!(state.settings().tab, clicked);
    state.handle(&panels, area, &press(KeyCode::Tab));
    assert_eq!(state.settings().tab, clicked + 1);
    let mut release = KeyEvent::from_code(KeyCode::Tab);
    release.kind = KeyEventKind::Release;
    assert_eq!(
        state.handle(&panels, area, &Event::Key(release)),
        InspectorAction::Ignored
    );
}

#[test]
fn both_dividers_drag_resize_and_persist_without_recording_private_state() {
    let panels: &[&dyn InspectorPanel] = &[&Large("wide"), &Large("tiny")];
    let area = Rect::new(6, 4, 118, 21);
    for layout in [InspectorLayout::Columns, InspectorLayout::Stacked] {
        let mut state = InspectorState::new(InspectorSettings {
            tab: 1,
            layout,
            ..Default::default()
        });
        let regions = Inspector::new(panels, &state).regions(area);
        let handle = regions.divider.position();
        let start = regions.body.position();
        state.handle(
            panels,
            area,
            &mouse(MouseEventKind::Down(MouseButton::Left), handle),
        );
        state.handle(
            panels,
            area,
            &mouse(MouseEventKind::Drag(MouseButton::Left), start),
        );
        assert_eq!(state.settings().split, 10);
        state.handle(
            panels,
            area,
            &mouse(MouseEventKind::Up(MouseButton::Left), start),
        );
        assert_eq!(
            state.handle(
                panels,
                area,
                &mouse(MouseEventKind::Drag(MouseButton::Left), handle)
            ),
            InspectorAction::Ignored
        );
        state.select(23);
        let saved = state.settings().to_string();
        let restored = InspectorState::new(saved.parse().unwrap());
        assert_eq!(restored.settings(), state.settings());
        assert_eq!(restored.selected, None);
    }
    for s in [
        "",
        "v2 auto 15 0 true",
        "v1 auto 0 0 true",
        "v1 auto 20 1 true extra",
        "v1 odd 50 1 true",
    ] {
        assert_eq!(s.parse::<InspectorSettings>(), Err(InvalidSettings));
    }
}

#[test]
fn replay_clips_to_both_the_area_and_buffer_and_never_selects_a_wrong_frame() {
    let mut frames = PerfSession::with_capacity(20);
    for _ in 0..22 {
        frames.record(FrameSample::default());
    }
    let mut state = InspectorState::default();
    state.select(2);
    assert_eq!(
        Inspector::new(&[&frames], &state).selection().unwrap().row,
        0
    );
    frames.record(FrameSample::default());
    assert_eq!(Inspector::new(&[&frames], &state).selection(), None);
    state.follow();
    let mut events = EventLog::with_capacity(2);
    events.record(data(0));
    let clip = Rect::new(5, 4, 65, 24);
    let bounds = Rect::new(0, 0, 120, 40);
    for size in [(0, 0), (1, 1), (3, 2), (27, 5), (68, 11), (101, 33)] {
        let area = Rect::new(2, 3, size.0, size.1);
        for panels in [&[] as &[&dyn InspectorPanel], &[&frames], &[&events]] {
            let mut clipped = Buffer::filled(clip, Cell::new('x'));
            let mut reference = Buffer::filled(bounds, Cell::new('x'));
            let status = "長".repeat(200);
            let view = Inspector::new(panels, &state).paused(true).status(&status);
            view.render(area, &mut reference);
            view.render(area, &mut clipped);
            for p in clip.positions() {
                assert_eq!(reference.get(p), clipped.get(p), "at {p:?}, {size:?}");
            }
        }
    }
}
