//! `rstui-devtools` — opt-in, in-process performance tracking and
//! Chrome-DevTools-style introspection for apps built on rstui (ADR 0018).
//!
//! This crate is a **dev/debug leaf**: it depends on
//! `rstui-core`/`-widgets`/`-runtime`, never the reverse, and the shipped
//! libraries gain no dependency and keep `unsafe_code = "forbid"`. You add
//! it when you want to *measure your own app*; nothing in rstui's core is
//! affected by its existence.
//!
//! # What it gives you
//!
//! - [`Inspector`] projects borrowed [`InspectorPanel`]s including live
//!   frames, a filtered [`EventLog`] and application-defined panels.
//! - [`alloc::CountingAllocator`] — a `#[global_allocator]`-installable
//!   shim over the system allocator that counts every allocation,
//!   deallocation, and live/peak byte with atomics. One line in your
//!   binary and every keystroke's heap cost is observable.
//! - [`PerfSession`] — a caller-owned ring buffer of per-frame
//!   [`FrameSample`]s (phase `Duration`s, the RT-01 `produced` flag,
//!   coalesced input count, input→frame latency, per-frame allocation
//!   delta) plus order-statistic [`Aggregate`]s (min/median/p95/p99/max).
//!   It is *model state you own* — the ADR-0012 `ScrollState`/`Input`
//!   seam — not retained widget state.
//!
//! - [`DevToolsAdapter`] — bridges the runtime
//!   [`FrameObserver`](rstui_runtime::FrameObserver) (ADR 0018 §3) to a
//!   caller-owned [`PerfMeter`], pairing each frame's phase timings with
//!   its [`CountingAllocator`](alloc::CountingAllocator) heap delta.
//! - [`DevTools`] — a Chrome-DevTools-style overlay (ADR 0018 §5), a pure
//!   projection of the [`PerfMeter`] (Performance / Memory / Events /
//!   Inspect tabs), built only from existing `rstui-widgets` primitives.
//!
//! - [`panels`] — ready-made adapters for viewports, table projections
//!   and form validation. Enable `cache-stats` for render cache lookups
//!   and `data` for queries, route matches, page loading, pacing and sync.
//!   `keymap` adds effective shortcuts. `ai` adds runs, agents and requests.
//!
//! # Allocation tracking
//!
//! Install the [counting allocator](alloc#install-in-your-binary) in the
//! application, then take snapshots around the work to measure. Keep setup
//! and reporting outside the interval. Snapshots only read atomics.
//!
//! ```standalone_crate
//! use rstui_core::{Terminal, TestBackend};
//! use rstui_devtools::alloc::{CountingAllocator, snapshot};
//!
//! #[global_allocator]
//! static GLOBAL: CountingAllocator = CountingAllocator::system();
//!
//! fn main() {
//!     let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
//!     terminal.draw(|f| f.render_widget("Loading", f.area())).unwrap();
//!     let before = snapshot();
//!     terminal.draw(|f| f.render_widget("Ready", f.area())).unwrap();
//!     let work = snapshot().delta(&before);
//!     assert_eq!((work.allocs, work.bytes), (0, 0));
//! }
//! ```
//!
//! # Why a separate crate (ADR 0018 §2)
//!
//! A `GlobalAlloc` impl is irreducibly `unsafe`; the workspace forbids
//! `unsafe_code` (ADR 0003 §1) and no `#[allow]` lifts a `forbid`. Rather
//! than weaken the guarantee for everyone *using* rstui's core to serve a
//! debug-only need, the one audited allocator shim lives here, in a crate
//! you opt into, held to the same lint bar as the rest of the workspace
//! except that single line.

pub mod alloc;
mod input_trace;
pub mod inspector;
mod observer;
pub mod overlay;
pub mod panels;
mod session;

pub use input_trace::{InputBatch, InputTrace, PreviousFrame};
pub use inspector::{
    Diagnostic, EventLog, Inspector, InspectorAction, InspectorFields, InspectorHit,
    InspectorLayout, InspectorPanel, InspectorRow, InspectorSelection, InspectorSettings,
    InspectorState, InvalidSettings, SourceLocation,
};
pub use observer::{DevToolsAdapter, PerfMeter};
pub use overlay::DevTools;
pub use session::{Aggregate, FrameSample, InputStats, PerfSession, Phase, WindowTotals};
