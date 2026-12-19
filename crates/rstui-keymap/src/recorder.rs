//! User-editable shortcuts. The recorder owns the draft until Enter.

use crate::{Action, BindingConflict, Chord, KeySequence, Keymaps};
use rstui_core::{
    Buffer, Color, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, Line, Rect, Span, Style, Widget,
};

/// The host decides when to close the recorder or persist a saved override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recording {
    /// No change, for example a release or an empty submission.
    Ignored,
    /// The draft was edited.
    Changed,
    /// No more chords fit.
    Full,
    /// Another shortcut would be hidden. The original binding remains active.
    Conflict(BindingConflict),
    /// No overrides changed.
    Cancelled,
    /// The override is live. Persist [`Keymaps::overrides`] if desired.
    Saved,
}

/// Editable shortcut prompt. Keep the original dispatch contexts active
/// while recording, route events here first and close after save or cancel.
///
/// ```
/// use rstui_core::{KeyCode, KeyEvent};
/// use rstui_keymap::{Action, Keymaps, Recording, ShortcutRecorder};
/// let mut maps = Keymaps::new();
/// let mut draft = ShortcutRecorder::new(Action::Help);
/// draft.handle(KeyEvent::from_code(KeyCode::F(6)), &mut maps);
/// assert_eq!(draft.handle(KeyEvent::from_code(KeyCode::Enter), &mut maps), Recording::Saved);
/// assert_eq!(maps.overrides().next(), Some((Action::Help, "f6")));
/// ```
#[derive(Debug, Clone)]
pub struct ShortcutRecorder {
    action: Action,
    scope: Option<&'static str>,
    append: bool,
    pending: KeySequence,
    clear: bool,
    label: String,
    conflict: Option<BindingConflict>,
}

impl ShortcutRecorder {
    /// Begin a new recording for `action`.
    #[must_use]
    pub fn new(action: Action) -> Self {
        Self {
            action,
            scope: None,
            append: false,
            pending: KeySequence::default(),
            clear: false,
            label: String::with_capacity(32 * crate::MAX_CHORDS),
            conflict: None,
        }
    }
    /// Begin a new draft in the same preallocated recorder. Use an
    /// existing named scope to edit just its shortcut. Append mode keeps
    /// the old bindings and checks them for conflicts too.
    pub fn begin(&mut self, action: Action, scope: Option<&'static str>, append: bool) {
        self.clear();
        self.action = action;
        self.scope = scope;
        self.append = append;
        self.clear = false;
    }
    /// The current draft without its display formatting.
    #[must_use]
    pub fn sequence(&self) -> &KeySequence {
        &self.pending
    }
    /// The first conflicting binding, if any, at the last update.
    #[must_use]
    pub fn conflict(&self) -> Option<BindingConflict> {
        self.conflict
    }

    /// Recheck after the active map or contexts change.
    pub fn refresh(&mut self, maps: &Keymaps) {
        self.conflict = maps.check_candidate((!self.append).then_some(self.action), &self.pending);
        self.label.clear();
        self.pending
            .append_display(maps.effective_ref().leader, &mut self.label);
    }

    /// Append a normalized chord directly, including a key that would
    /// otherwise edit this prompt. A failed append leaves the draft intact.
    pub fn record(&mut self, chord: Chord, maps: &Keymaps) -> Recording {
        if matches!(chord.code, KeyCode::Char(c) if c.is_control() || (c.is_whitespace() && c!=' '))
        {
            return Recording::Ignored;
        }
        if !self.pending.push(chord) {
            return Recording::Full;
        }
        self.clear = false;
        self.refresh(maps);
        Recording::Changed
    }
    /// Clear the draft and propose disabling the binding on acceptance.
    pub fn clear(&mut self) {
        self.pending = KeySequence::default();
        self.clear = true;
        self.label.clear();
        self.conflict = None;
    }
    /// Validate against the current scopes and apply the override.
    pub fn accept(&mut self, maps: &mut Keymaps) -> Recording {
        if !self.clear && self.pending.is_empty() {
            return Recording::Ignored;
        }
        self.refresh(maps);
        if let Some(conflict) = self.conflict {
            return Recording::Conflict(conflict);
        }
        let mut keys = if self.append && !self.clear {
            maps.alternatives(self.scope, self.action)
        } else {
            String::new()
        };
        if !keys.is_empty() {
            keys.push(',');
        }
        keys.push_str(&self.pending.spec());
        if let Some(scope) = self.scope {
            if !maps.set_override_in(scope, self.action, keys) {
                return Recording::Ignored;
            }
        } else {
            maps.set_override(self.action, keys);
        }
        Recording::Saved
    }
    /// Esc cancels. Delete proposes disabling the action. Backspace undoes
    /// one press. Enter accepts. Modified variants can be recorded.
    pub fn handle(&mut self, key: KeyEvent, maps: &mut Keymaps) -> Recording {
        if key.kind != KeyEventKind::Press {
            return Recording::Ignored;
        }
        if key.modifiers == KeyModifiers::NONE {
            match key.code {
                KeyCode::Esc => {
                    self.clear();
                    self.clear = false;
                    return Recording::Cancelled;
                }
                KeyCode::Enter => return self.accept(maps),
                KeyCode::Delete => {
                    self.clear();
                    return Recording::Changed;
                }
                KeyCode::Backspace => {
                    if self.pending.pop().is_none() && !self.clear {
                        return Recording::Ignored;
                    }
                    self.clear = false;
                    self.refresh(maps);
                    return Recording::Changed;
                }
                _ => {}
            }
        }
        self.record(Chord::from_event(&key), maps)
    }
}

impl Widget for &ShortcutRecorder {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let keys = if self.clear {
            "Disabled"
        } else if self.label.is_empty() {
            "Press keys…"
        } else {
            &self.label
        };
        let first = [
            Span::raw(self.action.id()),
            Span::raw("  "),
            Span::styled(keys, Style::new().fg(Color::Cyan)),
        ];
        Line::render_spans(&first, area, buf, Style::new());
        if area.height <= 1 {
            return;
        }
        let (message, id) = match self.conflict {
            Some(BindingConflict::Leader) => ("Reserved leader key", ""),
            Some(BindingConflict::Exact(a)) => ("Already used by ", a.id()),
            Some(BindingConflict::Shorter(a)) => ("Starts with ", a.id()),
            Some(BindingConflict::Longer(a)) => ("Would block ", a.id()),
            None => (
                "Enter save   Esc cancel   Backspace undo   Delete disable",
                "",
            ),
        };
        let style = if self.conflict.is_some() {
            Style::new().fg(Color::Yellow)
        } else {
            Style::new()
        };
        let second = Rect::new(area.x, area.y.saturating_add(1), area.width, 1);
        Line::render_spans(&[Span::raw(message), Span::raw(id)], second, buf, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Capture, Dispatch, Keymap};

    fn press(c: char) -> KeyEvent {
        KeyEvent::from_code(KeyCode::Char(c))
    }
    fn keymap() -> Keymaps {
        Keymaps::from_maps(vec![
            Keymap::new("Docs")
                .bound(Action::Palette, &["g d d", "g d t"])
                .bound(Action::Quit, &["q"])
                .bound_in("editor", Action::Cut, &["g a"]),
        ])
    }

    #[test]
    fn complete_mismatch_expire_and_cancel_multistep_sequences() {
        let mut maps = keymap();
        assert_eq!(maps.dispatch(&press('g'), 0), Dispatch::Pending);
        assert_eq!(maps.dispatch(&press('d'), 950), Dispatch::Pending);
        assert_eq!(maps.continuations().len(), 2);
        assert_eq!(
            maps.dispatch(&press('d'), 1950),
            Dispatch::Act(Action::Palette)
        );
        assert_eq!(maps.dispatch(&press('g'), 2000), Dispatch::Pending);
        assert_eq!(maps.dispatch(&press('d'), 3001), Dispatch::Fall);
        maps.dispatch(&press('g'), 3050);
        maps.dispatch(&press('d'), 3060);
        assert_eq!(
            maps.dispatch(&press('q'), 3070),
            Dispatch::Act(Action::Quit)
        );
        maps.dispatch(&press('g'), 4000);
        maps.cancel_sequence();
        assert_eq!(maps.dispatch(&press('d'), 4010), Dispatch::Fall);
    }

    #[test]
    fn active_scope_controls_prefix_errors_and_hints() {
        let mut maps = keymap();
        let conflict = |maps: &Keymaps, text: &str| {
            maps.conflict_for(Action::Help, &KeySequence::parse(text, None).unwrap())
        };
        assert_eq!(
            conflict(&maps, "q"),
            Some(BindingConflict::Exact(Action::Quit))
        );
        assert_eq!(
            conflict(&maps, "q q"),
            Some(BindingConflict::Shorter(Action::Quit))
        );
        assert_eq!(
            conflict(&maps, "g d"),
            Some(BindingConflict::Longer(Action::Palette))
        );
        assert_eq!(conflict(&maps, "g a"), None);
        maps.register_context("editor", Capture::Text);
        maps.set_context("editor");
        assert_eq!(conflict(&maps, "q"), None);
        assert_eq!(
            conflict(&maps, "g a"),
            Some(BindingConflict::Exact(Action::Cut))
        );
        assert_eq!(maps.dispatch(&press('q'), 1), Dispatch::Fall);
        assert_eq!(maps.dispatch(&press('g'), 2), Dispatch::Pending);
        assert_eq!(maps.continuations().len(), 1);
        assert_eq!(maps.continuations()[0].1, Action::Cut);
        maps.pop_context();
        assert!(!maps.armed());
    }

    #[test]
    fn recording_round_trips_delimiters_and_does_not_apply_conflicts_or_releases() {
        let mut maps = keymap();
        let mut recorder = ShortcutRecorder::new(Action::Help);
        recorder.handle(press('q'), &mut maps);
        assert_eq!(
            recorder.accept(&mut maps),
            Recording::Conflict(BindingConflict::Exact(Action::Quit))
        );
        assert_eq!(maps.overrides().count(), 0);
        assert_eq!(
            recorder.handle(KeyEvent::from_code(KeyCode::Esc), &mut maps),
            Recording::Cancelled
        );
        for c in ['+', ',', 'g'] {
            assert_eq!(recorder.handle(press(c), &mut maps), Recording::Changed);
            for kind in [KeyEventKind::Repeat, KeyEventKind::Release] {
                assert_eq!(
                    recorder.handle(KeyEvent { kind, ..press(c) }, &mut maps),
                    Recording::Ignored
                );
            }
        }
        assert_eq!(recorder.accept(&mut maps), Recording::Saved);
        let (action, spec) = maps.overrides().next().unwrap();
        assert_eq!(spec, "plus comma g");
        let mut restored = keymap();
        assert_eq!(
            restored.load_overrides(&format!("{} = {spec}", action.id())),
            1
        );
        assert_eq!(restored.dispatch(&press('+'), 0), Dispatch::Pending);
        assert_eq!(restored.dispatch(&press(','), 1), Dispatch::Pending);
        assert_eq!(
            restored.dispatch(&press('g'), 2),
            Dispatch::Act(Action::Help)
        );
        recorder.clear();
        assert_eq!(recorder.accept(&mut restored), Recording::Saved);
        assert_eq!(restored.dispatch(&press('+'), 3), Dispatch::Fall);
    }
}
