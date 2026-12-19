fn replay_updates() {
    use rstui_core::{Color, KeyCode, Position, Style};
    use rstui_runtime::{
        App, Cmd, Event, Frame, Harness,
        differential::{Step, compare_hits, replay_with, sample},
    };
    struct Tick(u16);
    impl App for Tick {
        type Message = u16;
        fn on_event(&self, event: Event) -> Option<u16> {
            event.as_key_press().map(|_| 2)
        }
        fn on_tick(&self) -> Option<u16> {
            Some(1)
        }
        fn update(&mut self, n: u16) -> Cmd<u16> {
            self.0 += n;
            Cmd::none()
        }
        fn view(&self, frame: &mut Frame<'_>) {
            let at = Position::new(self.0, 0);
            frame.set_cursor_position(at);
            frame
                .buffer_mut()
                .set_cell(at, 'λ', Style::new().fg(Color::Cyan));
        }
    }
    let mut a = Harness::new(Tick(0), 400, 120);
    let mut b = Harness::new(Tick(0), 400, 120);
    let pool = [
        Step::key(KeyCode::Down),
        Step::Tick,
        Step::Input(Event::FocusLost),
    ];
    let start = snapshot();
    for step in sample(17, &pool).take(128) {
        replay_with(
            &mut a,
            &mut b,
            std::slice::from_ref(step),
            |left, right, s| {
                s.apply(left);
                s.apply(right);
            },
            |left, right| {
                compare_hits(
                    left.backend().buffer().area(),
                    |pos| pos.x == left.app().0,
                    |pos| pos.x == right.app().0,
                )
            },
        )
        .unwrap();
    }
    check_allocations(
        start,
        "replay, draw and compare styled screens, cursors and hit targets without snapshots",
    );
}
