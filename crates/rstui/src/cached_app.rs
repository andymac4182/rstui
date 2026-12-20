//! Per-app render storage for custom drivers and asynchronous applications.

use crate::runtime::{App, Cmd, Event, Frame};
use crate::widgets::RenderCache;
use std::{cell::RefCell, time::Duration};

/// An app whose widgets share storage across draws.
///
/// Use with a [harness](crate::runtime::Harness), a custom driver or an
/// observer. The facade's synchronous and asynchronous entry points already
/// supply a cache. Each wrapper retains its own parsed documents, rasters and
/// scratch buffers and exposes them only during `view`. Other tasks on the
/// same thread can draw between frames without inheriting that state.
///
/// Drive this type on the UI thread. The cache is local to the app and
/// cannot move between threads. Workers can still send data and messages.
///
/// ```
/// use rstui::prelude::*;
///
/// struct Notes;
/// impl App for Notes {
///     type Message = ();
///     fn update(&mut self, _: ()) -> Cmd<()> { Cmd::none() }
///     fn view(&self, frame: &mut Frame<'_>) {
///         frame.render_widget(Markdown::new("**Ready**"), frame.area());
///     }
/// }
/// let mut test = Harness::new(CachedApp::new(Notes), 400, 120);
/// test.message(());
/// assert!(test.snapshot().contains("Ready"));
/// ```
#[derive(Debug, Default)]
pub struct CachedApp<A> {
    app: A,
    cache: RefCell<RenderCache>,
}

impl<A> CachedApp<A> {
    /// Wrap an application. Storage grows on first use.
    #[must_use]
    pub fn new(app: A) -> Self {
        Self {
            app,
            cache: RefCell::new(RenderCache::new()),
        }
    }

    /// Inspect the model after an update.
    #[must_use]
    pub fn app(&self) -> &A {
        &self.app
    }

    /// Access the underlying application between frames.
    pub fn app_mut(&mut self) -> &mut A {
        &mut self.app
    }

    /// Access the cache between frames, for example to clear retained sources.
    pub fn cache_mut(&mut self) -> &mut RenderCache {
        self.cache.get_mut()
    }

    /// Return the app and release all retained render storage.
    #[must_use]
    pub fn into_inner(self) -> A {
        self.app
    }
}

impl<A: App> App for CachedApp<A> {
    type Message = A::Message;

    fn init(&mut self) -> Cmd<A::Message> {
        self.app.init()
    }

    fn on_event(&self, event: Event) -> Option<A::Message> {
        self.app.on_event(event)
    }

    fn tick_rate(&self) -> Option<Duration> {
        self.app.tick_rate()
    }

    fn on_tick(&self) -> Option<A::Message> {
        self.app.on_tick()
    }

    fn update(&mut self, message: A::Message) -> Cmd<A::Message> {
        self.app.update(message)
    }

    fn view(&self, frame: &mut Frame<'_>) {
        self.cache.borrow_mut().scope(|| self.app.view(frame));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::{KeyEvent, Terminal, TestBackend},
        runtime::Harness,
    };
    use std::{
        cell::Cell,
        panic::{AssertUnwindSafe, catch_unwind},
    };

    #[derive(Default)]
    struct Probe {
        updates: u32,
        draws: Cell<u32>,
        interrupt: bool,
    }

    #[derive(Default)]
    struct Scratch(u32);

    impl App for Probe {
        type Message = u32;
        fn init(&mut self) -> Cmd<u32> {
            Cmd::message(1)
        }
        fn on_event(&self, event: Event) -> Option<u32> {
            (event == Event::Key(KeyEvent::char('j'))).then_some(10)
        }
        fn on_tick(&self) -> Option<u32> {
            Some(100)
        }
        fn tick_rate(&self) -> Option<Duration> {
            Some(Duration::from_secs(1))
        }
        fn update(&mut self, n: u32) -> Cmd<u32> {
            self.updates += n;
            Cmd::none()
        }
        fn view(&self, _: &mut Frame<'_>) {
            RenderCache::with_scratch(|s: &mut Scratch| {
                s.0 += 1;
                self.draws.set(s.0);
                assert!(!self.interrupt, "interrupted draw");
            });
        }
    }

    #[test]
    fn two_apps_on_the_same_thread_keep_their_own_storage() {
        let mut a = Harness::new(CachedApp::new(Probe::default()), 80, 24);
        let mut b = Harness::new(CachedApp::new(Probe::default()), 80, 24);
        assert_eq!(a.app().tick_rate(), Some(Duration::from_secs(1)));
        a.handle(Event::Key(KeyEvent::char('j')));
        b.message(3);
        a.tick();
        assert_eq!(a.app().app().updates, 111);
        assert_eq!(b.app().app().updates, 4);
        assert_eq!(a.app().app().draws.get(), 3);
        assert_eq!(b.app().app().draws.get(), 2);
    }

    #[test]
    fn interrupted_view_restores_outer_scope_and_releases_borrow() {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let mut app = CachedApp::new(Probe {
            interrupt: true,
            ..Probe::default()
        });
        RenderCache::new().scope(|| {
            RenderCache::with_scratch(|s: &mut Scratch| s.0 = 20);
            assert!(
                catch_unwind(AssertUnwindSafe(|| {
                    terminal.draw(|f| app.view(f)).unwrap();
                }))
                .is_err()
            );
            RenderCache::with_scratch(|s: &mut Scratch| assert_eq!(s.0, 20));
        });
        app.app_mut().interrupt = false;
        terminal.draw(|f| app.view(f)).unwrap();
        assert_eq!(app.app().draws.get(), 2);
        app.cache_mut().clear();
        terminal.draw(|f| app.view(f)).unwrap();
        assert_eq!(app.into_inner().draws.get(), 1);
    }
}
