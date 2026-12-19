//! The ACP transport: a tokio task owning the agent child process and the
//! official ACP SDK JSON-RPC connection, bridged to the synchronous rstui reducer.
//!
//! # Why a separate task + channels
//!
//! The ACP SDK is async and streaming; the rstui reducer is synchronous and
//! deterministic (ADR 0011 keeps the reducer `await`-free). The seam between
//! them is two channels:
//!
//! - app → driver: a tokio [`UnboundedSender`](tokio::sync::mpsc::UnboundedSender)
//!   of [`DriverCmd`] (prompts, cancel, permission answers, shutdown).
//! - driver → app: a `std::sync::mpsc` of [`AcpEvent`]. The reducer drains it
//!   with a re-armed `Cmd::perform` (the runtime runs that blocking `recv` on
//!   `spawn_blocking`, so it never stalls the loop) — the idiomatic Elm
//!   "subscription" over this runtime.
//!
//! The SDK dispatches ordered turn responses independently of the command
//! loop. The permission queue holds reply handles while the user decides,
//! so updates and cancellation still flow through the connection.

mod driver;
mod events;
mod richui;
mod wire;

pub use driver::{Protocol, spawn_driver, spawn_with_protocol};
pub use events::{
    AcpEvent, AuthOption, DriverCmd, DriverHandle, Elicitation, ModeOption, ModelOption,
    PermissionChoice, PermissionOption, RemoteSession, Review, TodoEntry, TodoStatus, ToolBody,
    ToolCallInfo, ToolCallPatch, ToolKind, ToolStatus, WireDir,
};
pub use richui::{
    MessageSegment, RichAction, RichDoc, RichUiFormat, RichUiPayload, click as rich_click,
    render_capability_meta, render_source as render_rich_ui, segments as message_segments,
    split_message as split_rich_ui,
};
