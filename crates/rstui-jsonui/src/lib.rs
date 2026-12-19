//! `rstui-jsonui` — a declarative agent-driven UI engine for rstui.
//!
//! An agent emits a JSON UI document. This crate renders it through
//! rstui widgets. Three formats share a projection target.
//!
//! - [`a2ui`]: Google **A2UI** v0.10 — the six-message surface protocol,
//!   the 18-component basic catalog, JSON-Pointer data binding with the
//!   `Dynamic*`/`formatString` resolver, `ChildList` templating, the
//!   action return channel, and capability negotiation.
//!   [SurfaceSet](a2ui::SurfaceSet) also handles multi-surface A2UI
//!   activities, named roots and 1.0 component bindings.
//! - [`standard`] handles Standard UI 0.1 activities, core documents,
//!   atomic updates, scoped controls and confirmed host intents.
//! - [`jsonrender`]: Vercel **json-render** — the flat
//!   `{root, elements, state}` element map, the twelve-step `$`-expression
//!   prop resolver, the eight directives, the RFC-6902 patch stream
//!   compiler, and the host-extensible component registry.
//!
//! # The one projection target, no retained tree
//!
//! Parse and project on changes. The resulting [`tree::UiNode`] is
//! caller-owned presentation data that can be reused across draws.
//! [`tree::HitMap`] turns coordinates into control ids for reducers.
//!
//! - [`value`] provides A2UI and json-render pointer semantics.
//! - [`delta`] provides atomic JSON Patch and Merge Patch updates.
//! - [`tree`]: [`UiNode`], the projection target, plus the
//!   `render` walker and the `hit` accessor.
//! - [`capability`]: the descriptors each format advertises to an agent
//!   (the A2UI `a2uiClientCapabilities`, the json-render catalog) so the
//!   agent knows what this client can render.
//!
//! Parsing and rendering are **total**: hostile, truncated, or
//! unknown-component JSON degrades to a placeholder (the formats' own
//! progressive-rendering contract), never a panic or a blanked screen.

pub mod capability;
pub mod chart;
pub mod color;
/// Atomic application-state changes shared with the data library.
pub use rstui_data::delta;
pub mod tree;
pub mod value;

pub mod a2ui;
pub mod jsonrender;
pub mod standard;

// Crate-root re-exports of the entry points + the shared projection
// vocabulary (the format engines' rich internals stay reached via
// `a2ui::`/`jsonrender::`, the `mermaid::` precedent).
pub use a2ui::{A2uiClientAction, A2uiServerMessage, A2uiSurface};
pub use capability::{
    A2UI_CATALOG_ID, A2UI_VERSION, JSON_RENDER_CATALOG_ID, client_capabilities,
    render_capability_summary,
};
pub use jsonrender::{JsonRenderDoc, Spec};
pub use tree::{
    CrossAlign, HitMap, HitRect, Justify, KeyValueRow, NodeId, Severity, TextVariant, UiNode,
};
pub use value::DataModel;
