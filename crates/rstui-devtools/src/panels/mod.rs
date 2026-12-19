//! Ready-to-use adapters for the [`Inspector`](crate::Inspector).
//!
//! These panels are cheap to rebuild in both the view and the reducer.
//! They borrow state, never read table cells or form values, and do not
//! subscribe to changes. Keep the order of any caller-supplied slices
//! stable so their indices keep referring to the same items.
//!
//! ```
//! use rstui_core::{Buffer, Rect, VirtualAxis, Widget};
//! use rstui_devtools::{Inspector, InspectorPanel, InspectorState};
//! use rstui_devtools::panels::{FormPanel, ViewportPanel};
//! use rstui_widgets::{AxisWindow, FormState};
//!
//! let axis = VirtualAxis::uniform(1_000_000, 3);
//! let windows = [("Orders", AxisWindow::new(&axis, 300_000, 80).pinned(1, 1))];
//! let mut form = FormState::new();
//! form.register(1, "Account");
//! let panels: &[&dyn InspectorPanel] = &[&ViewportPanel::new(&windows), &FormPanel::new(&form)];
//! let mut buf = Buffer::empty(Rect::new(0, 0, 120, 32));
//! Inspector::new(panels, &InspectorState::default()).render(buf.area(), &mut buf);
//! ```

#[cfg(feature = "ai")]
mod agents;
#[cfg(feature = "keymap")]
mod bindings;
#[cfg(feature = "cache-stats")]
mod cache;
#[cfg(feature = "data")]
mod query;
#[cfg(feature = "data")]
mod services;
#[cfg(feature = "data")]
mod store;
#[cfg(feature = "ai")]
pub use agents::RunPanel;
mod widgets;
#[cfg(feature = "data")]
pub use query::QueryPanel;
#[cfg(feature = "data")]
pub use services::RoutePanel;
#[cfg(feature = "data")]
pub use store::StorePanel;

pub use widgets::{FormPanel, TablePanel, ViewportPanel};

#[cfg(test)]
mod tests;
