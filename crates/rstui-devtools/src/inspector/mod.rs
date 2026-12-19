//! A tabbed inspection workspace. The application owns its panels and
//! dispatches requests to pause, clear, follow source links or edit filters.
//! Rendering and hit testing both read the same borrowed snapshots.
//!
//! ```
//! use rstui_core::{Buffer, Event, KeyCode, KeyEvent, Rect, Widget};
//! use rstui_devtools::{Diagnostic, EventLog, Inspector, InspectorPanel, InspectorState, PerfSession};
//! use rstui_widgets::LogLevel;
//! let mut log = EventLog::with_capacity(4096);
//! log.record(Diagnostic::new(LogLevel::Info, "jobs", "loaded").here());
//! let frames = PerfSession::with_capacity(300);
//! let panels: &[&dyn InspectorPanel] = &[&frames, &log];
//! let mut state = InspectorState::default();
//! let area = Rect::new(0, 0, 80, 18);
//! state.handle(panels, area, &Event::Key(KeyEvent::from_code(KeyCode::Tab)));
//! let mut buf = Buffer::empty(area);
//! Inspector::new(panels, &state).render(area, &mut buf);
//! assert_eq!(Inspector::new(panels, &state).selection().unwrap().key, 1);
//! ```

mod event_log;
mod frames;
mod panel;
mod settings;
mod state;
#[cfg(test)]
mod tests;
mod view;

pub use event_log::{Diagnostic, EventLog};
pub use panel::{InspectorFields, InspectorPanel, InspectorRow, SourceLocation};
pub use settings::{InspectorLayout, InspectorSettings, InvalidSettings};
pub use state::{InspectorAction, InspectorState};
pub use view::{Inspector, InspectorHit, InspectorSelection};
