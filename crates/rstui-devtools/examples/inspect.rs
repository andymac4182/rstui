//! Interactive inspector. Record live runtime frames alongside a simulated
//! event feed. Supply an optional JSON path to remember the layout.
//!
//! ```text
//! cargo run --release -p rstui-devtools --example inspect -- layout.json
//! ```

#[path = "inspect/grid.rs"]
mod grid;

use rstui_core::{Event, InlineText, KeyCode, KeyModifiers, Rect};
use rstui_data::{JsonFile, Persisted};
use rstui_devtools::{
    DevToolsAdapter, Diagnostic, EventLog, Inspector, InspectorAction, InspectorSettings,
    InspectorState, PerfMeter, SourceLocation, alloc::CountingAllocator,
};
use rstui_runtime::{App, Cmd, Frame};
use rstui_widgets::{LogLevel, RenderCache};
use std::{cell::Cell, error::Error, path::Path, rc::Rc, time::Duration};

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator::system();

fn preferences(path: &Path) -> Result<Persisted<String>, Box<dyn Error>> {
    Ok(Persisted::json(JsonFile::new(path, 1), || {
        InspectorSettings::default().to_string()
    })?)
}

fn save(prefs: &mut Persisted<String>, navigation: &InspectorState) -> Result<(), Box<dyn Error>> {
    prefs.set(navigation.settings().to_string());
    // The terminal has already been restored. No filesystem work in view.
    if let Some(request) = prefs.prepare() {
        prefs.apply(request.write())?;
    }
    Ok(())
}

struct Monitor {
    meter: Rc<PerfMeter>,
    log: EventLog,
    grid: grid::Grid,
    showing_grid: bool,
    navigation: InspectorState,
    area: Cell<Rect>,
    generated: u64,
    editing: bool,
    draft: String,
    location: Option<SourceLocation>,
}

enum Msg {
    Batch,
    Input(Event),
}

impl Monitor {
    fn new(meter: Rc<PerfMeter>, settings: InspectorSettings) -> Self {
        let log = EventLog::with_capacity(100_000);
        let mut model = Self {
            meter,
            navigation: InspectorState::new(settings),
            grid: grid::Grid::new(&log),
            showing_grid: false,
            log,
            area: Cell::new(Rect::ZERO),
            generated: 0,
            editing: false,
            draft: String::with_capacity(96),
            location: None,
        };
        model.append();
        model
    }

    fn append(&mut self) {
        // One batch per tick. Keep application payloads out of diagnostics.
        for _ in 0..100 {
            self.generated += 1;
            let i = self.generated;
            let mut e = match i % 13 {
                0 => Diagnostic::new(LogLevel::Warn, "delivery", "retry").here(),
                1 => Diagnostic::new(LogLevel::Info, "delivery", "confirmed").here(),
                2 => Diagnostic::new(LogLevel::Debug, "queries", "cache hit").here(),
                3 => Diagnostic::new(LogLevel::Trace, "channels", "scroll").here(),
                4 if i % 11 == 0 => Diagnostic::new(LogLevel::Error, "delivery", "offline").here(),
                5 => Diagnostic::new(LogLevel::Info, "storage", "checkpoint").here(),
                _ => Diagnostic::new(LogLevel::Info, "channels", "received").here(),
            };
            e.correlation = Some(i / 13);
            e.duration = Some(Duration::from_micros(100 + i % 247));
            self.log.record(e);
        }
        self.grid.refresh(&self.log);
    }

    fn input(&mut self, event: &Event) -> Cmd<Msg> {
        let key = event.as_key_press();
        if key.is_some_and(|k| {
            k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL)
        }) {
            return Cmd::quit();
        }
        if self.editing {
            match key.map(|k| k.code) {
                Some(KeyCode::Esc) => self.editing = false,
                Some(KeyCode::Enter) => {
                    self.log.set_filter(self.log.filter().0, &self.draft);
                    self.grid.refresh(&self.log);
                    self.navigation.follow();
                    self.editing = false;
                }
                Some(KeyCode::Backspace) => {
                    self.draft.pop();
                }
                Some(KeyCode::Char(c))
                    if self.draft.len() + c.len_utf8() <= 96 && !c.is_control() =>
                {
                    self.draft.push(c)
                }
                _ => {}
            }
            return Cmd::none();
        }
        if key.is_some_and(|k| k.code == KeyCode::Char('q')) {
            return Cmd::quit();
        }
        self.location = None;
        if key.is_some_and(|k| k.code == KeyCode::F(12)) {
            self.showing_grid = !self.showing_grid;
            return Cmd::none();
        }
        // Release the frame snapshot before calling meter.clear or changing
        // the application's state. No mutable borrow escapes the observer.
        let action = if self.showing_grid {
            match key.map(|key| key.code) {
                Some(KeyCode::Esc) => return Cmd::quit(),
                Some(KeyCode::Char(' ')) => InspectorAction::TogglePause,
                _ => return Cmd::none(),
            }
        } else {
            self.meter.with_session(|session| {
                self.grid
                    .with_panels(&self.log, session, self.area.get(), |panels| {
                        self.navigation.handle(panels, self.area.get(), event)
                    })
            })
        };
        match action {
            InspectorAction::Close => return Cmd::quit(),
            InspectorAction::TogglePause => {
                let pause = !self.meter.paused();
                self.meter.set_paused(pause);
                self.log.set_paused(pause);
            }
            InspectorAction::Clear(tab @ (0 | 1)) => {
                if tab == 0 {
                    self.log.clear();
                    self.grid.refresh(&self.log);
                } else {
                    self.meter.clear();
                }
                self.navigation.follow();
            }
            InspectorAction::Filter(0) => {
                self.draft.clear();
                self.draft.push_str(self.log.filter().1);
                self.editing = true;
            }
            InspectorAction::Level(0) => {
                let next = match self.log.filter().0 {
                    LogLevel::Trace => LogLevel::Debug,
                    LogLevel::Debug => LogLevel::Info,
                    LogLevel::Info => LogLevel::Warn,
                    LogLevel::Warn => LogLevel::Error,
                    LogLevel::Error => LogLevel::Trace,
                };
                self.draft.clear();
                self.draft.push_str(self.log.filter().1);
                self.log.set_filter(next, &self.draft);
                self.grid.refresh(&self.log);
                self.navigation.follow();
            }
            InspectorAction::Activate(item) => self.navigation.select(item.key),
            InspectorAction::Source(source) => self.location = Some(source),
            _ => {}
        }
        Cmd::none()
    }
}

impl App for Monitor {
    type Message = Msg;
    fn tick_rate(&self) -> Option<Duration> {
        (!self.meter.paused()).then_some(Duration::from_millis(20))
    }
    fn on_tick(&self) -> Option<Msg> {
        Some(Msg::Batch)
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Key(k) if k.is_press() => Some(Msg::Input(event)),
            Event::Resize(_) | Event::Mouse(_) | Event::FocusLost => Some(Msg::Input(event)),
            _ => None,
        }
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Input(e) => return self.input(&e),
            Msg::Batch if !self.meter.paused() => self.append(),
            _ => {}
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        self.area.set(frame.area());
        if self.showing_grid {
            self.grid.render(&self.log, frame, self.meter.paused());
            return;
        }
        let (level, query) = self.log.filter();
        let status: InlineText<256> = if self.editing {
            InlineText::new(format_args!("/{}▏  Enter apply  Esc cancel", self.draft))
        } else if let Some(loc) = self.location {
            InlineText::new(format_args!("{}:{}:{}", loc.file, loc.line, loc.column))
        } else if self.navigation.settings().tab == 0 {
            InlineText::new(format_args!(
                "{} /{}  l level  / filter  F12 grid  Space pause  c clear  q quit",
                level.tag(),
                query
            ))
        } else if self.navigation.settings().tab == 1 {
            InlineText::new(format_args!("F12 grid  Space pause  c clear  q quit"))
        } else {
            InlineText::new(format_args!("F12 grid  Space pause  q quit"))
        };
        self.meter.with_session(|session| {
            self.grid
                .with_panels(&self.log, session, frame.area(), |panels| {
                    let widget = Inspector::new(panels, &self.navigation)
                        .paused(self.meter.paused())
                        .status(&status);
                    frame.render_widget(widget, frame.area());
                });
        });
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut prefs = std::env::args_os()
        .nth(1)
        .map(|s| preferences(Path::new(&s)))
        .transpose()?;
    let settings = prefs
        .as_ref()
        .map(|p| p.get().parse())
        .transpose()?
        .unwrap_or_default();
    let meter = Rc::new(PerfMeter::with_capacity(4096));
    let app = Monitor::new(Rc::clone(&meter), settings);
    let mut observer = DevToolsAdapter::new(&meter);
    let app =
        RenderCache::new().scope(|| rstui_crossterm::run_app_with_observer(app, &mut observer))?;
    if let Some(prefs) = &mut prefs {
        save(prefs, &app.navigation)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::KeyEvent;
    use rstui_devtools::InspectorLayout;
    use rstui_runtime::Harness;

    fn send(h: &mut Harness<Monitor>, k: KeyCode) {
        h.handle(KeyEvent::from_code(k).into());
    }

    #[test]
    fn interactive_filter_pause_clear_and_restart_keep_only_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let mut prefs = preferences(&path).unwrap();
        let meter = Rc::new(PerfMeter::with_capacity(4096));
        let mut h = Harness::new(Monitor::new(meter, prefs.get().parse().unwrap()), 400, 120);
        for c in "/retry".chars() {
            send(&mut h, KeyCode::Char(c));
        }
        send(&mut h, KeyCode::Enter);
        assert_eq!(h.app().log.filter(), (LogLevel::Trace, "retry"));
        assert!(h.snapshot().contains("retry"));
        assert!(!h.snapshot().contains("received"));
        send(&mut h, KeyCode::Char(' '));
        let count = h.app().generated;
        h.tick();
        assert_eq!(h.app().generated, count);
        assert!(h.app().meter.paused() && h.app().log.is_paused());
        send(&mut h, KeyCode::Char('c'));
        assert_eq!(h.app().log.retained(), 0);
        send(&mut h, KeyCode::Char(' '));
        h.tick();
        assert_eq!(h.app().log.retained(), 100);
        send(&mut h, KeyCode::Tab);
        send(&mut h, KeyCode::Char('s'));
        send(&mut h, KeyCode::Char('-'));
        save(&mut prefs, &h.app().navigation).unwrap();
        let recovered = preferences(&path).unwrap();
        let settings: InspectorSettings = recovered.get().parse().unwrap();
        assert_eq!(settings.tab, 1);
        assert_eq!(settings.layout, InspectorLayout::Stacked);
        assert_eq!(settings.split, 50);
        assert!(!std::fs::read_to_string(path).unwrap().contains("retry"));
    }

    #[test]
    fn grid_and_panels_share_the_filtered_projection() {
        let meter = Rc::new(PerfMeter::with_capacity(32));
        let mut h = Harness::new(Monitor::new(meter, InspectorSettings::default()), 180, 36);
        for c in "/retry".chars() {
            send(&mut h, KeyCode::Char(c));
        }
        send(&mut h, KeyCode::Enter);
        render_checks(&mut h);
        h.tick();
        render_checks(&mut h);
        send(&mut h, KeyCode::Tab);
        send(&mut h, KeyCode::Tab);
        let text = h.snapshot();
        assert!(text.contains("15 rows") && !text.contains("stale"));
        send(&mut h, KeyCode::Tab);
        assert!(h.snapshot().contains("0..15 items"));
        send(&mut h, KeyCode::Down);
        assert!(h.snapshot().contains("0..5 items"));

        fn render_checks(h: &mut Harness<Monitor>) {
            send(h, KeyCode::F(12));
            let text = h.snapshot();
            assert!(text.contains("Sequence") && text.contains("retry"));
            assert!(!text.contains("received"));
            send(h, KeyCode::F(12));
            let text = h.snapshot();
            assert!(text.contains("retry") && !text.contains("received"));
        }
    }

    #[test]
    fn two_instances_cannot_silently_replace_each_others_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let mut a = preferences(&path).unwrap();
        let mut b = preferences(&path).unwrap();
        let mut nav = InspectorState::default();
        nav.select_panel(1);
        save(&mut a, &nav).unwrap();
        nav.select_panel(2);
        assert!(save(&mut b, &nav).is_err());
        let recovered = preferences(&path).unwrap();
        assert_eq!(recovered.get().parse::<InspectorSettings>().unwrap().tab, 1);
    }
}
