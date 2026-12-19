//! Compact feedback for a background resource. Map an application's
//! request state to this dependency-free presentation model.

use crate::Paragraph;
use rstui_core::{Alignment, Buffer, Color, Modifier, Rect, Style, Widget};

/// A user-visible phase of a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourcePhase {
    /// No request or value.
    Idle,
    /// Initial request in progress.
    Loading,
    /// Fresh result.
    Ready,
    /// Existing data remains available during a refresh.
    Refreshing,
    /// Previously loaded data may be out of date.
    Stale,
    /// An optimistic update awaits confirmation.
    Saving,
    /// No usable data.
    Failed,
    /// A failed refresh left an earlier value available.
    CachedError,
}

/// One-line status label with optional detail and a retry hint on failure.
#[derive(Debug, Clone, Copy)]
pub struct ResourceStatus<'a> {
    phase: ResourcePhase,
    detail: &'a str,
    retry: &'a str,
    style: Style,
}
impl<'a> ResourceStatus<'a> {
    /// Use the default phase labels and colors.
    #[must_use]
    pub fn new(phase: ResourcePhase) -> Self {
        Self {
            phase,
            detail: "",
            retry: "",
            style: Style::new(),
        }
    }
    /// Context such as a count, timestamp or safe error message.
    #[must_use]
    pub fn detail(mut self, detail: &'a str) -> Self {
        self.detail = detail;
        self
    }
    /// Recovery instruction, displayed only after an error.
    #[must_use]
    pub fn retry(mut self, retry: &'a str) -> Self {
        self.retry = retry;
        self
    }
    /// Base style for the row.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }
}
impl Widget for ResourceStatus<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        use ResourcePhase::*;
        if area.is_empty() {
            return;
        }
        let (label, color) = match self.phase {
            Idle => ("Idle", Color::DarkGray),
            Loading => ("Loading…", Color::Cyan),
            Ready => ("Ready", Color::Green),
            Refreshing => ("Refreshing…", Color::Cyan),
            Stale => ("Stale", Color::Yellow),
            Saving => ("Saving…", Color::Yellow),
            Failed => ("Failed", Color::Red),
            CachedError => ("Using cached data", Color::Yellow),
        };
        let retry = if matches!(self.phase, Failed | CachedError) {
            self.retry
        } else {
            ""
        };
        let row = Rect::new(area.x, area.y, area.width, 1);
        let style = self.style;
        buf.set_style(row, style);
        Paragraph::render_runs(
            [
                (label, style.fg(color).add_modifier(Modifier::BOLD)),
                ("  ", style),
                (retry, style),
                (if retry.is_empty() { "" } else { "  " }, style),
                (self.detail, style),
            ]
            .into_iter(),
            Alignment::Left,
            None,
            row,
            buf,
        );
    }
}
