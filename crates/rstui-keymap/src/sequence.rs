//! Bounded shortcut sequences and prefix checks.

use super::{Action, Bind, Chord, Keymaps, Resolved, Trigger};
use rstui_core::{KeyCode, KeyModifiers};

/// Maximum number of chords in a shortcut. Storage is inline, including
/// the prefix held by the dispatcher between key presses.
pub const MAX_CHORDS: usize = 8;

/// A normalized sequence of up to [`MAX_CHORDS`] key presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySequence {
    keys: [Chord; MAX_CHORDS],
    len: u8,
}

// Hash only the normalized prefix, without the unused chord slots.
impl std::hash::Hash for KeySequence {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.chords().hash(state);
    }
}

const EMPTY: Chord = Chord {
    code: KeyCode::Esc,
    mods: KeyModifiers::NONE,
};

impl Default for KeySequence {
    fn default() -> Self {
        Self {
            keys: [EMPTY; MAX_CHORDS],
            len: 0,
        }
    }
}

impl From<Trigger> for KeySequence {
    fn from(trigger: Trigger) -> Self {
        let mut result = Self::default();
        match trigger {
            Trigger::Key(c) => {
                result.push(c);
            }
            Trigger::Chain(a, b) => {
                result.push(a);
                result.push(b);
            }
        }
        result
    }
}

impl KeySequence {
    /// Parse one whitespace-delimited sequence. A leading `<leader>`
    /// needs the active keymap's leader. An empty or oversized input fails.
    #[must_use]
    pub fn parse(text: &str, leader: Option<Chord>) -> Option<Self> {
        let mut parsed = Self::default();
        for part in text.split_whitespace() {
            let chord = if parsed.is_empty() && part.eq_ignore_ascii_case("<leader>") {
                leader?
            } else {
                Chord::parse(part)?
            };
            if !parsed.push(chord) {
                return None;
            }
        }
        (!parsed.is_empty()).then_some(parsed)
    }
    /// Add a chord. Return false at capacity, leaving the sequence unchanged.
    pub fn push(&mut self, chord: Chord) -> bool {
        let Some(next) = self.keys.get_mut(usize::from(self.len)) else {
            return false;
        };
        *next = chord;
        self.len += 1;
        true
    }
    /// Remove the most recent press.
    pub fn pop(&mut self) -> Option<Chord> {
        self.len = self.len.checked_sub(1)?;
        Some(std::mem::replace(
            &mut self.keys[usize::from(self.len)],
            EMPTY,
        ))
    }
    /// The normalized chords in dispatch order.
    #[must_use]
    pub fn chords(&self) -> &[Chord] {
        &self.keys[..usize::from(self.len)]
    }
    /// True before any presses have been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// Canonical override text. The empty sequence disables its action.
    #[must_use]
    pub fn spec(&self) -> String {
        if self.is_empty() {
            return "none".into();
        }
        join(self.chords(), Chord::append_spec)
    }
    /// Human-readable sequence with an optional leader label.
    #[must_use]
    pub fn display(&self, leader: Option<Chord>) -> String {
        let mut out = String::new();
        self.append_display(leader, &mut out);
        out
    }
    /// Append the label into caller-owned storage.
    pub fn append_display(&self, leader: Option<Chord>, out: &mut String) {
        self.write_display(leader, out).expect("writing to String");
    }
    /// Formats the sequence into a caller-owned writer.
    pub fn write_display(
        &self,
        leader: Option<Chord>,
        out: &mut impl std::fmt::Write,
    ) -> std::fmt::Result {
        for (i, key) in self.chords().iter().enumerate() {
            if i > 0 {
                out.write_char(' ')?;
            }
            if i == 0 && Some(*key) == leader && self.len > 1 {
                out.write_str("⟨leader⟩")?;
            } else {
                key.write_display(out)?;
            }
        }
        Ok(())
    }
}
pub(super) fn join(chords: &[Chord], format: fn(&Chord, &mut String)) -> String {
    let mut out = String::new();
    for key in chords {
        if !out.is_empty() {
            out.push(' ');
        }
        format(key, &mut out);
    }
    out
}

/// An exact or prefix collision within the currently active contexts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingConflict {
    /// The sequence is the configured leader alone.
    Leader,
    /// An existing action already uses this sequence.
    Exact(Action),
    /// An existing shorter binding would intercept this recording.
    Shorter(Action),
    /// This recording would intercept a longer existing binding.
    Longer(Action),
}

impl Keymaps {
    /// Check the same active scopes the dispatcher uses. The target action
    /// is excluded since the recorder replaces its own binding.
    #[must_use]
    pub fn conflict_for(&self, target: Action, candidate: &KeySequence) -> Option<BindingConflict> {
        self.check_candidate(Some(target), candidate)
    }

    pub(crate) fn check_candidate(
        &self,
        replace: Option<Action>,
        candidate: &KeySequence,
    ) -> Option<BindingConflict> {
        let keys = candidate.chords();
        if keys.is_empty() {
            return None;
        }
        if keys.len() == 1 && self.effective_ref().leader == Some(keys[0]) {
            return Some(BindingConflict::Leader);
        }
        for binding in self.eligible().filter(|b| Some(b.action) != replace) {
            for other in binding.triggers.as_slice() {
                if other == candidate {
                    return Some(BindingConflict::Exact(binding.action));
                }
                if keys.starts_with(other.chords()) {
                    return Some(BindingConflict::Shorter(binding.action));
                }
                if other.chords().starts_with(keys) {
                    return Some(BindingConflict::Longer(binding.action));
                }
            }
        }
        None
    }

    /// Pending chords, or an empty slice if no prefix is armed.
    #[must_use]
    pub fn pending_keys(&self) -> &[Chord] {
        self.pending.as_ref().map_or(&[], |(keys, _)| keys.chords())
    }

    /// Drop a partial sequence when the terminal loses focus or a modal opens.
    pub fn cancel_sequence(&mut self) {
        self.pending = None;
    }

    /// Saved user overrides, suitable for a preferences document.
    pub fn overrides(&self) -> impl ExactSizeIterator<Item = (Action, &str)> {
        self.overrides
            .iter()
            .map(|(action, spec)| (*action, spec.as_str()))
    }

    pub(super) fn match_sequence<'a>(
        bindings: impl Iterator<Item = &'a Bind>,
        candidate: &KeySequence,
    ) -> Resolved {
        let mut result = Resolved::Fall;
        for binding in bindings {
            for binding_keys in binding.triggers.as_slice() {
                if binding_keys.chords().starts_with(candidate.chords()) {
                    if binding_keys.len == candidate.len {
                        return Resolved::Act(binding.action);
                    }
                    result = Resolved::Pending;
                }
            }
        }
        result
    }
}
