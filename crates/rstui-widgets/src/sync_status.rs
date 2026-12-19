//! Progress and conflict controls for a durable queue. The reducer owns the
//! operation and must validate the confirmation before removing an edit.

use rstui_core::{
    Buffer, Color, InlineText, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, Modifier, Position,
    Rect, Style, Widget,
};

/// A projection of the current queue state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPhase {
    /// No pending edits.
    Clean,
    /// Local queue waiting for work.
    Queued,
    /// Local checkpoint in progress.
    Saving,
    /// No new remote deliveries.
    Offline,
    /// One edit is being sent.
    Sending,
    /// Time remaining before automatic retry, rounded up to seconds.
    Waiting(u64),
    /// Manual intervention is required after delivery failed.
    Failed,
    /// Edit conflicts with the receiver's state.
    Conflict,
    /// Local write can be retried.
    SaveFailed,
    /// Reconcile the checkpoint before permitting further writes.
    Reload,
    /// Confirm a decision for one specific failed edit.
    ConfirmDiscard,
}

/// Intent only. A second, distinct action is required to discard an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAction {
    /// Retry the held delivery or local write.
    Retry,
    /// Open confirmation for the failed delivery.
    Discard,
    /// Keep the edit and return to conflict details.
    Keep,
    /// Discard the edit associated with this confirmation.
    Confirm,
}

/// A responsive sync panel. One row holds a summary and actions. At three
/// rows or taller a second line explains the active edit or conflict.
/// Borrow the explanation from the model and omit sensitive payloads.
#[derive(Debug, Clone, Copy)]
pub struct SyncStatus<'a> {
    phase: SyncPhase,
    pending: usize,
    attempts: u32,
    detail: &'a str,
    focus: Option<SyncAction>,
    normal: Style,
    accent: Style,
    button: Style,
}

impl<'a> SyncStatus<'a> {
    /// Show the number of outstanding edits, including any active delivery.
    #[must_use]
    pub fn new(phase: SyncPhase, pending: usize) -> Self {
        use SyncPhase::*;
        let color = match phase {
            Clean => Color::Green,
            Reload | Conflict | Failed | ConfirmDiscard | SaveFailed => Color::Red,
            Waiting(_) | Offline => Color::Yellow,
            _ => Color::Cyan,
        };
        Self {
            phase,
            pending,
            attempts: 0,
            detail: "",
            focus: None,
            normal: Style::new(),
            accent: Style::new().fg(color).add_modifier(Modifier::BOLD),
            button: Style::new().fg(Color::Cyan),
        }
    }

    /// Expose the current state to a reducer or test.
    #[must_use]
    pub fn phase(self) -> SyncPhase {
        self.phase
    }

    /// Attempts on the first pending edit.
    #[must_use]
    pub fn attempts(mut self, attempts: u32) -> Self {
        self.attempts = attempts;
        self
    }

    /// Explanation of the operation or failure. Clipped in place.
    #[must_use]
    pub fn detail(mut self, detail: &'a str) -> Self {
        self.detail = detail;
        self
    }

    /// Highlight an action in the owning screen's focus model.
    #[must_use]
    pub fn focus(mut self, focus: Option<SyncAction>) -> Self {
        self.focus = focus;
        self
    }

    /// Normal text, status and action colors.
    #[must_use]
    pub fn styles(mut self, normal: Style, accent: Style, button: Style) -> Self {
        self.normal = normal;
        self.accent = accent;
        self.button = button;
        self
    }

    fn actions(self) -> &'static [(SyncAction, &'static str)] {
        use SyncAction::*;
        match self.phase {
            SyncPhase::Waiting(_) | SyncPhase::Failed | SyncPhase::Conflict => {
                &[(Retry, "[r] Retry"), (Discard, "[d] Discard…")]
            }
            SyncPhase::SaveFailed => &[(Retry, "[r] Retry")],
            SyncPhase::ConfirmDiscard => &[(Keep, "[n] Keep"), (Confirm, "[y] Discard")],
            _ => &[],
        }
    }

    /// Map an unmodified key press in a focused panel to an enabled action.
    /// Key repeats and Enter never confirm a discard.
    #[must_use]
    pub fn key(self, event: KeyEvent) -> Option<SyncAction> {
        if event.kind != KeyEventKind::Press || event.modifiers != KeyModifiers::NONE {
            return None;
        }
        let action = match event.code {
            KeyCode::Char('r') => SyncAction::Retry,
            KeyCode::Char('d') => SyncAction::Discard,
            KeyCode::Char('n') | KeyCode::Esc => SyncAction::Keep,
            KeyCode::Char('y') => SyncAction::Confirm,
            _ => return None,
        };
        self.actions()
            .iter()
            .any(|(a, _)| *a == action)
            .then_some(action)
    }

    /// Only complete, visible action labels can be clicked.
    #[must_use]
    pub fn hit_test(self, area: Rect, pos: Position) -> Option<SyncAction> {
        if !area.contains(pos) {
            return None;
        }
        let mut result = None;
        self.buttons(area, |bounds, _, action| {
            if bounds.contains(pos) {
                result = Some(action)
            }
        });
        result
    }

    // Return the width available for the heading. On one row, reserve
    // at least one cell for state, then keep as many complete actions as fit.
    fn buttons(self, area: Rect, mut draw: impl FnMut(Rect, &str, SyncAction)) -> u16 {
        if area.is_empty() {
            return 0;
        }
        let short = area.height == 1;
        let space = area.right().saturating_sub(area.x);
        let available = space.saturating_sub(if short { 2 } else { 0 });
        let mut width = 0;
        let labels = self.actions();
        let mut count = 0;
        for (_, label) in labels {
            let next = width + u16::from(width > 0) + label.chars().count() as u16;
            if next > available {
                break;
            }
            width = next;
            count += 1;
        }
        if count == 0 {
            return space;
        }
        let y = area.y.saturating_add(area.height.min(3) - 1);
        if y >= area.bottom() {
            return space;
        }
        let mut x = if short { area.right() - width } else { area.x };
        for &(action, label) in &labels[..count] {
            let len = label.chars().count() as u16;
            draw(Rect::new(x, y, len, 1), label, action);
            x = x.saturating_add(len + 1);
        }
        if short { space - width - 1 } else { space }
    }
}

impl Widget for SyncStatus<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        buf.set_style(
            Rect::new(area.x, area.y, area.width, area.height.min(3)),
            self.normal,
        );
        let mut put = |row: Rect, text: &str, style: Style| {
            let clip = row.intersection(buf.area());
            if clip.is_empty() {
                return;
            }
            let cells = buf.row_slice_mut(clip.y, clip.x..clip.right());
            for (cell, ch) in cells
                .iter_mut()
                .zip(text.chars().skip(usize::from(clip.x - row.x)))
            {
                cell.symbol = if ch.is_control() { ' ' } else { ch };
                cell.apply_style(style);
            }
        };
        let width = self.buttons(area, |bounds, label, action| {
            let mut style = self.normal.patch(self.button);
            if self.focus == Some(action) {
                style = style.add_modifier(Modifier::REVERSED);
            }
            put(bounds, label, style);
        });
        use SyncPhase::*;
        let title = match self.phase {
            Clean => "Synced",
            Queued => "Queued",
            Saving => "Saving locally",
            Offline => "Offline",
            Sending => "Sending",
            Waiting(_) => "Retry scheduled",
            Conflict => "Conflict",
            Failed => "Delivery failed",
            Reload => "Review local file",
            SaveFailed => "Local save failed",
            ConfirmDiscard => "Discard this edit?",
        };
        let header = InlineText::<64>::new(format_args!("   {} pending", self.pending));
        let suffix = match self.phase {
            Waiting(seconds) => InlineText::<64>::new(format_args!("   retry in {seconds}s")),
            _ if self.attempts > 0 => {
                InlineText::new(format_args!("   attempts {}", self.attempts))
            }
            _ => InlineText::new(format_args!("")),
        };
        let len = (title.len() as u16).min(width);
        put(
            Rect::new(area.x, area.y, len, 1),
            title,
            self.normal.patch(self.accent),
        );
        let mut x = area.x.saturating_add(len);
        let right = area.x.saturating_add(width);
        for segment in [header.as_str(), suffix.as_str()] {
            let size = (segment.len() as u16).min(right.saturating_sub(x));
            put(Rect::new(x, area.y, size, 1), segment, self.normal);
            x = x.saturating_add(size);
        }
        if area.height >= 3 || (area.height == 2 && self.actions().is_empty()) {
            put(
                Rect::new(area.x, area.y.saturating_add(1), area.width, 1),
                self.detail,
                self.normal,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::KeyModifiers;

    #[test]
    fn keyboard_and_mouse_actions_match_with_no_partial_targets() {
        for phase in [
            SyncPhase::Clean,
            SyncPhase::Queued,
            SyncPhase::Offline,
            SyncPhase::Saving,
            SyncPhase::Sending,
            SyncPhase::Waiting(u64::MAX),
            SyncPhase::Failed,
            SyncPhase::Conflict,
            SyncPhase::ConfirmDiscard,
            SyncPhase::Reload,
            SyncPhase::SaveFailed,
        ] {
            for width in 0..60 {
                for height in 0..=4 {
                    let area = Rect::new(6, 3, width, height);
                    let full = Rect::new(0, 0, 68, 9);
                    let mut buf = Buffer::empty(full);
                    let view = SyncStatus::new(phase, usize::MAX)
                        .attempts(u32::MAX)
                        .detail("München\nupdated")
                        .focus(Some(SyncAction::Retry));
                    view.render(area, &mut buf);
                    for pos in full.positions() {
                        let cell = buf.get(pos).unwrap();
                        let hit = view.hit_test(area, pos);
                        if !area.contains(pos) {
                            assert!(hit.is_none());
                            assert_eq!(cell.symbol, ' ');
                        }
                        if let Some(action) = hit {
                            assert_eq!(cell.fg, Color::Cyan);
                            let key = match action {
                                SyncAction::Retry => 'r',
                                SyncAction::Discard => 'd',
                                SyncAction::Confirm => 'y',
                                SyncAction::Keep => 'n',
                            };
                            assert_eq!(
                                view.key(KeyEvent::from_code(KeyCode::Char(key))),
                                Some(action)
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn destructive_confirmation_always_requires_a_separate_press() {
        let mut key = KeyEvent::from_code(KeyCode::Char('y'));
        let conflict = SyncStatus::new(SyncPhase::Conflict, 2);
        let prompt = SyncStatus::new(SyncPhase::ConfirmDiscard, 2);
        assert_eq!(conflict.key(key), None);
        assert_eq!(prompt.key(key), Some(SyncAction::Confirm));
        key.kind = KeyEventKind::Repeat;
        assert_eq!(prompt.key(key), None);
        key.kind = KeyEventKind::Press;
        key.modifiers = KeyModifiers::CONTROL;
        assert_eq!(prompt.key(key), None);
        assert_eq!(prompt.key(KeyEvent::from_code(KeyCode::Enter)), None);
        assert_eq!(
            prompt.key(KeyEvent::from_code(KeyCode::Esc)),
            Some(SyncAction::Keep)
        );
        assert_eq!(
            conflict.hit_test(Rect::new(0, 0, 8, 3), Position::new(1, 2)),
            None
        );
    }
}
