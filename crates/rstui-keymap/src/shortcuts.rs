//! Scoped overrides and preference editing.

use crate::{Action, Bind, KeySequence, Keymap, Keymaps};

impl Keymap {
    pub(super) fn override_binding(
        &mut self,
        scope: Option<&'static str>,
        action: Action,
        keys: &str,
    ) {
        let mut triggers = Vec::new();
        if !keys.trim().eq_ignore_ascii_case("none") {
            for spec in keys.split(',') {
                if let Some(seq) = KeySequence::parse(spec, self.leader) {
                    if self.keeps(&seq) && !triggers.contains(&seq) {
                        triggers.push(seq);
                    }
                }
            }
        }
        let mut matches = self
            .binds
            .iter_mut()
            .filter(|b| b.action == action && b.context == scope);
        if let Some(first) = matches.next() {
            first.triggers = triggers;
            for same in matches {
                same.triggers.clear();
            }
        } else if scope.is_none() {
            self.binds.push(Bind {
                action,
                triggers,
                context: None,
            });
        }
    }
    /// Accept a complete comma-separated list of sequences, or a request
    /// to disable a binding. A malformed alternative invalidates the list.
    #[must_use]
    pub fn valid_override(&self, keys: &str) -> bool {
        let keys = keys.trim();
        keys.is_empty()
            || keys.eq_ignore_ascii_case("none")
            || keys.split(',').all(|spec| {
                KeySequence::parse(spec, self.leader).is_some_and(|seq| self.keeps(&seq))
            })
    }
}

impl Keymaps {
    /// Whether this override can be expressed in a registered keymap.
    /// An alternative that is a reserved leader in another profile is
    /// automatically omitted by that profile.
    #[must_use]
    pub fn supports_override(&self, keys: &str) -> bool {
        self.sets
            .iter()
            .any(|profile| profile.map.valid_override(keys))
    }

    /// Change an existing binding for one named context. The action may have
    /// different global keys. Returns false for an unknown context/action pair
    /// or invalid syntax. The override follows that pair across profiles.
    pub fn set_override_in(
        &mut self,
        context: &str,
        action: Action,
        keys: impl Into<String>,
    ) -> bool {
        let Some(scope) = self
            .sets
            .iter()
            .flat_map(|m| &m.map.binds)
            .find(|b| b.action == action && b.context == Some(context))
            .and_then(|b| b.context)
        else {
            return false;
        };
        let keys = keys.into();
        if !self.supports_override(&keys) {
            return false;
        }
        self.scoped.retain(|(s, a, _)| *s != scope || *a != action);
        self.scoped.push((scope, action, keys));
        self.invalidate_bindings();
        true
    }

    /// Overridden keys in one named context or the unscoped profile.
    #[must_use]
    pub fn override_for(&self, context: Option<&str>, action: Action) -> Option<&str> {
        if let Some(context) = context {
            self.scoped
                .iter()
                .find(|(s, a, _)| *s == context && *a == action)
                .map(|(_, _, keys)| keys.as_str())
        } else {
            self.overrides
                .iter()
                .find(|(a, _)| *a == action)
                .map(|(_, keys)| keys.as_str())
        }
    }
    /// Visit the scoped part of a preferences document. Use
    /// [`Self::overrides`] for the remaining overrides.
    pub fn scoped_overrides(&self) -> impl ExactSizeIterator<Item = (&'static str, Action, &str)> {
        self.scoped
            .iter()
            .map(|(c, a, keys)| (*c, *a, keys.as_str()))
    }
    /// Restore one default binding in a named context or the unscoped profile.
    pub fn reset_override(&mut self, context: Option<&str>, action: Action) -> bool {
        if let Some(context) = context {
            let Some(i) = self
                .scoped
                .iter()
                .position(|(s, a, _)| *s == context && *a == action)
            else {
                return false;
            };
            self.scoped.remove(i);
        } else {
            let Some(i) = self.overrides.iter().position(|(a, _)| *a == action) else {
                return false;
            };
            self.overrides.remove(i);
        }
        self.invalidate_bindings();
        true
    }
    /// Remove every user override without changing the active profile or contexts.
    pub fn clear_overrides(&mut self) {
        self.overrides.clear();
        self.scoped.clear();
        self.invalidate_bindings();
    }
    pub(super) fn invalidate_bindings(&mut self) {
        self.customized.take();
        self.pending = None;
    }

    // Assemble the current alternatives only at save time. Context and
    // action identify the row, including individual screen-jump digits.
    pub(super) fn alternatives(&self, scope: Option<&str>, action: Action) -> String {
        let mut out = String::new();
        for seq in self
            .effective_ref()
            .binds
            .iter()
            .filter(|b| b.action == action && b.context == scope)
            .flat_map(|b| &b.triggers)
        {
            if !out.is_empty() {
                out.push(',')
            }
            for (i, chord) in seq.chords().iter().enumerate() {
                if i > 0 {
                    out.push(' ')
                }
                chord.append_spec(&mut out);
            }
        }
        out
    }
}
