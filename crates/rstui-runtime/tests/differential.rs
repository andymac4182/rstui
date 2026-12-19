//! Verify the replay driver with mismatches that plain snapshots miss.

use rstui_core::{Color, KeyCode, Position, Rect, Style};
use rstui_runtime::{
    App, Cmd, Event, Frame, Harness,
    differential::{
        Difference, Divergence, Step, compare_hits, compare_screens, minimize, replay, replay_with,
        sample,
    },
};

#[derive(Default)]
struct Counter {
    n: usize,
    altered: bool,
    cursor: Option<Position>,
    keep_running: bool,
    size: Option<rstui_core::Size>,
}
impl App for Counter {
    type Message = Event;
    fn on_event(&self, event: Event) -> Option<Event> {
        Some(event)
    }
    fn on_tick(&self) -> Option<Event> {
        Some(Event::FocusGained)
    }
    fn update(&mut self, event: Event) -> Cmd<Event> {
        match event {
            Event::FocusGained => self.n += 1,
            Event::Paste(t) => self.n += t.chars().count(),
            Event::Resize(size) => self.size = Some(size),
            ev if ev.is_key(KeyCode::Char('q')) && !self.keep_running => return Cmd::quit(),
            ev if ev.is_key(KeyCode::Down) => self.n += 1,
            _ => {}
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let style = if self.altered && self.n >= 2 {
            Style::new().fg(Color::Cyan)
        } else {
            Style::new()
        };
        frame.buffer_mut().set_cell(Position::new(2, 1), 'π', style);
        if let Some(p) = self.cursor {
            frame.set_cursor_position(p)
        }
    }
}
fn app(model: Counter) -> Harness<Counter> {
    Harness::new(model, 8, 3)
}

#[test]
fn step_zero_checks_visible_cursor_and_size() {
    let mut a = app(Counter::default());
    let at = Position::new(1, 2);
    let mut b = app(Counter {
        cursor: Some(at),
        ..Counter::default()
    });
    assert_eq!(
        replay(&mut a, &mut b, &[Step::Tick]),
        Err(Divergence {
            after: 0,
            difference: Difference::Cursor {
                expected: None,
                actual: Some(at)
            }
        })
    );
    assert_eq!(b.app().n, 0);
    Step::resize(0, 0).apply(&mut a);
    assert!(matches!(
        compare_screens(a.backend(), b.backend()),
        Err(Difference::Area { .. })
    ));
    let mut c = app(Counter::default());
    Step::resize(0, 0).apply(&mut c);
    compare_screens(a.backend(), c.backend()).unwrap();
}

#[test]
fn the_first_style_difference_stops_both_drivers_and_shrinks_to_its_cause() {
    let steps = [
        Step::resize(5, 2),
        Step::Input(Event::FocusLost),
        Step::Tick,
        Step::key(KeyCode::Down),
        Step::Tick,
    ];
    let run = |input: &[Step]| {
        let mut a = app(Counter::default());
        let mut b = app(Counter {
            altered: true,
            ..Counter::default()
        });
        replay(&mut a, &mut b, input)
    };
    let err = run(&steps).unwrap_err();
    assert_eq!(err.after, 4);
    assert!(matches!(err.difference,Difference::Cell{at,expected,actual}
        if at==Position::new(2,1) && expected.symbol==actual.symbol && actual.fg==Color::Cyan));
    let small = minimize(&steps[..err.after], |t| {
        run(t).is_err_and(|e| e.difference == err.difference)
    })
    .unwrap();
    assert_eq!(small, &steps[2..4]);
    let mut a = app(Counter::default());
    let mut b = app(Counter {
        altered: true,
        ..Counter::default()
    });
    replay(&mut a, &mut b, &steps).unwrap_err();
    assert_eq!(a.snapshot(), b.snapshot());
    assert_eq!(a.app().n, 2);
    assert_eq!(b.app().n, 2);
}

#[test]
fn resize_updates_both_surfaces_and_models_and_exit_is_observable() {
    let mut a = app(Counter::default());
    let mut b = app(Counter::default());
    let steps = [
        Step::resize(400, 120),
        Step::Input(Event::Paste("Δ🙂".into())),
        Step::key(KeyCode::Char('q')),
        Step::Tick,
    ];
    replay(&mut a, &mut b, &steps).unwrap();
    for h in [&a, &b] {
        assert!(!h.is_running());
        assert_eq!(h.app().size, Some(rstui_core::Size::new(400, 120)));
        assert_eq!(h.backend().buffer().area(), Rect::new(0, 0, 400, 120));
        assert_eq!(h.app().n, 2);
    }
    let mut a = app(Counter::default());
    let mut b = app(Counter {
        keep_running: true,
        ..Counter::default()
    });
    assert_eq!(
        replay(&mut a, &mut b, &steps),
        Err(Divergence {
            after: 3,
            difference: Difference::Running {
                expected: false,
                actual: true
            }
        })
    );
}

#[test]
fn domain_inputs_and_target_comparison_can_fail_even_with_identical_screens() {
    let mut a = app(Counter::default());
    let mut b = app(Counter::default());
    let mut inspections = 0;
    let err = replay_with(
        &mut a,
        &mut b,
        &[false, true, true],
        |a, b, edit| {
            if *edit {
                a.message(Event::FocusGained);
                b.message(Event::FocusGained);
            }
        },
        |a, b| {
            inspections += 1;
            compare_hits(
                Rect::new(2, 1, 6, 2),
                |_| Some(a.app().n),
                |p| (p.x < 5 || b.app().n == 0).then_some(b.app().n),
            )
        },
    )
    .unwrap_err();
    assert_eq!(inspections, 3);
    assert_eq!(
        err,
        Divergence {
            after: 2,
            difference: Difference::Hit(Position::new(5, 1))
        }
    );
    assert_eq!(a.app().n, 1);
    assert_eq!(b.app().n, 1);
    assert!(compare_hits(Rect::new(0, 0, 0, 123), |_| panic!(), |_| false).is_ok());
}

#[test]
fn seeded_choices_are_repeatable_and_reduction_revisits_earlier_inputs() {
    let pool = [0, 1, 2, 3];
    let a: Vec<_> = sample(13, &pool).take(100).copied().collect();
    let b: Vec<_> = sample(13, &pool).take(100).copied().collect();
    assert_eq!(a, b);
    assert!(pool.iter().all(|v| a.contains(v)));
    assert_eq!(sample::<u8>(0, &[]).next(), None);
    assert_eq!(minimize(&a, |_| false), None);
    assert_eq!(minimize(&a, |_| true), Some(vec![]));
    let fails = |s: &[u8]| s.windows(2).any(|pair| pair == [3, 1]);
    let reduced = minimize(&a, fails).unwrap();
    assert_eq!(reduced, [3, 1]);
}

#[test]
fn reduction_is_one_deletion_minimal_even_for_nonmonotone_checks() {
    for seed in 0..512 {
        let mut t: Vec<_> = sample(seed, &[0, 1, 2]).take(16).copied().collect();
        t.extend([1, 2, 1]);
        let fails = |xs: &[u8]| xs.contains(&1) && xs.contains(&2) && !xs.ends_with(&[0, 0]);
        let minimal = minimize(&t, fails).unwrap();
        assert!(fails(&minimal));
        for i in 0..minimal.len() {
            let mut shorter = minimal.clone();
            shorter.remove(i);
            assert!(
                !fails(&shorter),
                "seed {seed}, original {t:?}, reduced {minimal:?}"
            );
        }
    }
}
