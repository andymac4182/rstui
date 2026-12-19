//! Release-aware held-key hints. Opt in only for a backend that reports release events.

use crate::{Chord, Dispatch, Keymaps};
use rstui_core::{Event, KeyEvent, KeyEventKind};

/// A chord as it was first pressed. Repeat events do not change its start time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldKey {
    /// Normalized key and modifiers from the initial press.
    pub chord: Chord,
    /// Monotonic clock provided by the caller at key down.
    pub since_ms: u64,
    /// Number of auto-repeats seen after the initial press.
    pub repeats: u32,
}

/// Current key presses on a release-aware input backend. The default is off
/// so ordinary terminals never show stuck keys. The capacity is a hard
/// bound. A full tracker ignores additional presses until a key is released.
#[derive(Debug, Default)]
pub struct HeldKeys {
    down: Vec<HeldKey>,
    limit: usize,
}
impl Clone for HeldKeys {
    fn clone(&self) -> Self {
        let mut result = Self::with_releases(self.limit);
        result.down.extend_from_slice(&self.down);
        result
    }
}
impl HeldKeys {
    /// Opt into tracking at most `limit` simultaneous keys. Zero disables it.
    #[must_use]
    pub fn with_releases(limit: usize) -> Self {
        Self {
            down: Vec::with_capacity(limit),
            limit,
        }
    }
    /// Whether tracking is enabled.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.limit != 0
    }
    /// Held keys in press order.
    #[must_use]
    pub fn pressed(&self) -> &[HeldKey] {
        &self.down
    }
    /// Elapsed hold time for this exact chord. Backwards clock jumps saturate.
    #[must_use]
    pub fn duration_ms(&self, chord: Chord, now_ms: u64) -> Option<u64> {
        self.down
            .iter()
            .find(|k| k.chord == chord)
            .map(|k| now_ms.saturating_sub(k.since_ms))
    }
    /// Clear hints, for example on a modal or backend change.
    pub fn clear(&mut self) {
        self.down.clear()
    }
    /// Observe a key or focus event. Modifiers can be released before the
    /// key itself. Match key-up by normalized code to avoid leaving a hint active.
    /// Returns whether the visible state changed.
    pub fn update(&mut self, event: &Event, now_ms: u64) -> bool {
        match event {
            Event::FocusLost | Event::FocusGained => {
                let changed = !self.down.is_empty();
                self.clear();
                changed
            }
            Event::Key(key) if self.enabled() => self.key(*key, now_ms),
            _ => false,
        }
    }
    fn key(&mut self, key: KeyEvent, now_ms: u64) -> bool {
        let chord = Chord::from_event(&key);
        let existing = self
            .down
            .iter()
            .position(|held| held.chord.code == chord.code);
        match (key.kind, existing) {
            (KeyEventKind::Release, Some(i)) => {
                self.down.remove(i);
            }
            (KeyEventKind::Repeat, Some(i)) => {
                self.down[i].repeats = self.down[i].repeats.saturating_add(1);
            }
            (KeyEventKind::Press, None) if self.down.len() < self.limit => {
                self.down.push(HeldKey {
                    chord,
                    since_ms: now_ms,
                    repeats: 0,
                });
            }
            _ => return false,
        }
        true
    }
}

impl Keymaps {
    /// Dispatch an input event, dropping any incomplete prefix on focus
    /// changes. Only key presses and repeats are eligible for commands.
    pub fn dispatch_event(&mut self, event: &Event, now_ms: u64) -> Dispatch {
        match event {
            Event::Key(key) if key.is_press() => self.dispatch(key, now_ms),
            Event::FocusLost | Event::FocusGained => {
                self.cancel_sequence();
                Dispatch::Fall
            }
            _ => Dispatch::Fall,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Keymap};
    use rstui_core::{KeyCode, KeyModifiers};

    #[test]
    fn press_repeat_and_release_ignore_changed_modifiers_and_reset_on_blur() {
        let mut held = HeldKeys::default();
        let mut key = KeyEvent::new(KeyCode::Char('S'), KeyModifiers::CONTROL);
        assert!(!held.update(&Event::Key(key), 1));
        held = HeldKeys::with_releases(1);
        assert!(held.update(&Event::Key(key), 5));
        assert!(!held.update(&Event::Key(KeyEvent::char('q')), 6));
        key.kind = KeyEventKind::Repeat;
        assert!(held.update(&Event::Key(key), 9));
        assert_eq!(held.pressed()[0].repeats, 1);
        assert_eq!(
            held.duration_ms(Chord::parse("ctrl+s").unwrap(), 22),
            Some(17)
        );
        key = KeyEvent::char('s');
        key.kind = KeyEventKind::Release;
        assert!(held.update(&Event::Key(key), 31));
        assert!(held.pressed().is_empty());
        assert!(held.update(&Event::Key(KeyEvent::char('q')), 32));
        assert!(held.update(&Event::FocusLost, 35));
        assert!(held.pressed().is_empty());
    }

    #[test]
    fn blur_or_focus_gained_clears_partial_sequences_and_release_never_dispatches() {
        let mut maps = Keymaps::from_maps(vec![Keymap::new("test").bound(Action::Help, &["g h"])]);
        let mut release = KeyEvent::char('h');
        release.kind = KeyEventKind::Release;
        for change in [Event::FocusLost, Event::FocusGained] {
            assert_eq!(
                maps.dispatch_event(&Event::Key(KeyEvent::char('g')), 0),
                Dispatch::Pending
            );
            assert_eq!(maps.dispatch_event(&Event::Key(release), 1), Dispatch::Fall);
            assert!(maps.armed());
            assert_eq!(maps.dispatch_event(&change, 2), Dispatch::Fall);
            assert!(!maps.armed());
            assert_eq!(
                maps.dispatch_event(&Event::Key(KeyEvent::char('h')), 3),
                Dispatch::Fall
            );
        }
    }
}
