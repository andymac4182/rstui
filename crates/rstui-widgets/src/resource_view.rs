//! A data panel with consistent loading, empty, failure and refresh behavior.

use crate::{ResourcePhase, ResourceStatus, Skeleton};
use rstui_core::{
    Buffer, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, Modifier, Position, Rect, Style, Widget,
};

/// User interaction with a resource panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceAction {
    /// Start a new request in the reducer.
    Retry,
}

/// Wrap any widget in a resource state. First loads use a skeleton, a
/// failed refresh keeps its previous content, and a successful empty
/// result can have its own message. The caller supplies a safe summary
/// for [`Self::detail`] and dispatches retries outside the render loop.
///
/// ```
/// use rstui_widgets::{ResourceView,ResourcePhase,ResourceAction};
/// use rstui_core::{Rect,Position};
/// let pane=ResourceView::new(ResourcePhase::CachedError,"Last successful value")
///     .detail("Network timeout").retry("[Retry]");
/// let area=Rect::new(5,1,40,8);
/// assert_eq!(pane.content_area(area).height,7);
/// assert_eq!(pane.hit_test(area,Position::new(42,8)),Some(ResourceAction::Retry));
/// ```
#[derive(Debug, Clone, Copy)]
pub struct ResourceView<'a, W> {
    phase: ResourcePhase,
    content: W,
    empty: Option<&'a str>,
    retry: &'a str,
    detail: &'a str,
    tick: usize,
    style: Style,
    button: Style,
}

impl<'a, W> ResourceView<'a, W> {
    /// Display content according to the current phase.
    #[must_use]
    pub fn new(phase: ResourcePhase, content: W) -> Self {
        Self {
            phase,
            content,
            empty: None,
            retry: "[Retry]",
            detail: "",
            tick: 0,
            style: Style::new(),
            button: Style::new().add_modifier(Modifier::REVERSED),
        }
    }
    /// Replace the content with this empty-result message when present.
    /// Progress and cached error messages remain visible.
    #[must_use]
    pub fn empty(mut self, message: Option<&'a str>) -> Self {
        self.empty = message;
        self
    }
    /// Safe status detail. Never display unfiltered connection URLs or keys.
    #[must_use]
    pub fn detail(mut self, message: &'a str) -> Self {
        self.detail = message;
        self
    }
    /// Retry label. An empty string disables this action.
    #[must_use]
    pub fn retry(mut self, label: &'a str) -> Self {
        self.retry = label;
        self
    }
    /// Caller-owned loading animation tick.
    #[must_use]
    pub fn tick(mut self, tick: usize) -> Self {
        self.tick = tick;
        self
    }
    /// Styles for the panel and its retry action.
    #[must_use]
    pub fn styles(mut self, panel: Style, retry: Style) -> Self {
        self.style = panel;
        self.button = retry;
        self
    }
    fn can_retry(&self) -> bool {
        !self.retry.is_empty()
            && matches!(
                self.phase,
                ResourcePhase::Failed | ResourcePhase::CachedError
            )
    }
    /// Viewport available to the content widget or its empty-result label.
    #[must_use]
    pub fn content_area(&self, area: Rect) -> Rect {
        use ResourcePhase::*;
        let height = match self.phase {
            Idle | Failed | Loading => 0,
            Ready => area.height,
            _ => area.height.saturating_sub(1),
        };
        Rect::new(area.x, area.y, area.width, height)
    }
    /// Status and retry row. New loads and failures use the first row.
    #[must_use]
    pub fn status_area(&self, area: Rect) -> Rect {
        use ResourcePhase::*;
        let y = match self.phase {
            Ready => return Rect::new(area.x, area.y, area.width, 0),
            Idle | Loading | Failed => area.y,
            _ => area.bottom().saturating_sub(1).max(area.y),
        };
        Rect::new(area.x, y, area.width, area.height.min(1))
    }
    /// Clipped bounds of the retry button, if available.
    #[must_use]
    pub fn retry_area(&self, area: Rect) -> Option<Rect> {
        if !self.can_retry() || area.is_empty() {
            return None;
        }
        let row = self.status_area(area);
        let width = self.retry.chars().take(usize::from(row.width)).count() as u16;
        Some(Rect::new(
            row.right().saturating_sub(width).max(row.x),
            row.y,
            width,
            1,
        ))
    }
    /// Map a pointer through the same layout as rendering.
    #[must_use]
    pub fn hit_test(&self, area: Rect, p: Position) -> Option<ResourceAction> {
        self.retry_area(area)
            .filter(|button| button.contains(p))
            .map(|_| ResourceAction::Retry)
    }
    /// Map an unmodified R or Enter press on a focused panel to retry.
    /// Ignore repeats to avoid submitting duplicate requests.
    #[must_use]
    pub fn key(&self, event: KeyEvent) -> Option<ResourceAction> {
        (self.can_retry()
            && event.kind == KeyEventKind::Press
            && event.modifiers == KeyModifiers::NONE
            && matches!(event.code, KeyCode::Char('r') | KeyCode::Enter))
        .then_some(ResourceAction::Retry)
    }
}

impl<W: Widget> Widget for ResourceView<'_, W> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        buf.set_style(area, self.style);
        let body = self.content_area(area);
        let mut row = self.status_area(area);
        if let Some(button) = self.retry_area(area) {
            row.width = button.x.saturating_sub(row.x).saturating_sub(1);
            buf.set_style(button, self.button);
            self.retry.render(button, buf);
        }
        if !row.is_empty() {
            ResourceStatus::new(self.phase)
                .detail(self.detail)
                .retry("")
                .style(self.style)
                .render(row, buf);
        }
        if !body.is_empty() {
            if let Some(message) = self.empty {
                message.render(body, buf);
            } else {
                self.content.render(body, buf);
            }
        } else if self.phase == ResourcePhase::Loading && area.height > 1 {
            let placeholder = Rect::new(
                area.x,
                area.y.saturating_add(1),
                area.width,
                area.height - 1,
            );
            Skeleton::new()
                .lines(placeholder.height.div_ceil(2))
                .tick(self.tick)
                .render(placeholder, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ResourcePhase::*;

    #[test]
    fn geometry_retry_and_visible_cells_match() {
        for phase in [
            Idle,
            Loading,
            Ready,
            Refreshing,
            Stale,
            Saving,
            Failed,
            CachedError,
        ] {
            for w in 0..=32 {
                for h in 0..=5 {
                    let area = Rect::new(6, 7, w, h);
                    let pane = ResourceView::new(phase, "content").tick(usize::MAX);
                    let mut b = Buffer::empty(area);
                    pane.render(area, &mut b);
                    assert_eq!(
                        pane.key(KeyEvent::char('r')).is_some(),
                        matches!(phase, Failed | CachedError)
                    );
                    for p in area.positions() {
                        let cell = b.get(p).unwrap();
                        assert_eq!(
                            pane.hit_test(area, p).is_some(),
                            cell.modifier.contains(Modifier::REVERSED)
                        );
                    }
                    let height = match phase {
                        Ready => h,
                        Idle | Loading | Failed => 0,
                        _ => h.saturating_sub(1),
                    };
                    assert_eq!(pane.content_area(area).height, height);
                    if w > 0 && height > 0 {
                        assert_eq!(b.get(Position::new(6, 7)).unwrap().symbol, 'c');
                    }
                }
            }
        }
    }
    #[test]
    fn disabled_retry_and_empty_message() {
        let area = Rect::new(0, 0, 42, 3);
        let pane = ResourceView::new(CachedError, "old")
            .empty(Some("Empty"))
            .retry("");
        let mut b = Buffer::empty(area);
        pane.render(area, &mut b);
        assert_eq!(b.get(Position::ORIGIN).unwrap().symbol, 'E');
        assert_eq!(pane.retry_area(area), None);
        assert_eq!(pane.key(KeyCode::Enter.into()), None);
        let mut repeat = KeyEvent::char('r');
        repeat.kind = KeyEventKind::Repeat;
        assert_eq!(ResourceView::new(Failed, "").key(repeat), None);
    }
}
