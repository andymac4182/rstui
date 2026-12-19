//! Borrowed inspection of the effective binding table.
use super::{Action, Bind, Capture, Chord, KeySequence, Keymaps};
use std::fmt;

/// An action's configured alternatives in a single context. Formatting a
/// binding writes the sequences directly with the active leader convention.
#[derive(Clone, Copy, Debug)]
pub struct BindingInfo<'a> {
    /// Includes custom actions and individual screen jump targets.
    pub action: Action,
    /// `None` for a global binding.
    pub context: Option<&'static str>,
    /// Current alternatives after applying overrides. May be empty.
    pub sequences: &'a [KeySequence],
    /// This context participates in dispatch, even if the action is
    /// disabled or another context takes priority for a particular chord.
    pub in_scope: bool,
    leader: Option<Chord>,
}

impl fmt::Display for BindingInfo<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.sequences.is_empty() {
            return f.write_str("—");
        }
        for (i, seq) in self.sequences.iter().enumerate() {
            if i > 0 {
                f.write_str(" / ")?;
            }
            seq.write_display(self.leader, f)?;
        }
        Ok(())
    }
}

// Evaluate the active capture mode once, even when iterating many entries.
struct Scope<'a> {
    stack: &'a [&'static str],
    text: Option<&'static str>,
}

impl Scope<'_> {
    fn describe<'a>(&self, b: &'a Bind, leader: Option<Chord>) -> BindingInfo<'a> {
        BindingInfo {
            action: b.action,
            context: b.context,
            sequences: b.triggers.as_slice(),
            in_scope: self.allows(b.context),
            leader,
        }
    }
    fn allows(&self, context: Option<&'static str>) -> bool {
        if let Some(top) = self.text {
            context == Some(top)
        } else {
            context.is_none_or(|name| self.stack.contains(&name))
        }
    }
}

impl Keymaps {
    fn scope(&self) -> Scope<'_> {
        Scope {
            stack: &self.ctx,
            text: self
                .context()
                .filter(|name| self.capture_of(name) == Capture::Text),
        }
    }

    pub(super) fn eligible(&self) -> impl Iterator<Item = &Bind> {
        self.eligible_indexed().map(|(_, b)| b)
    }
    pub(super) fn eligible_indexed(&self) -> impl Iterator<Item = (usize, &Bind)> {
        let map = self.effective_ref();
        let scope = self.scope();
        let all = map.binds.as_slice();
        let globals = if scope.text.is_none() { all } else { &[] };
        let scoped = if scope.stack.is_empty() { &[] } else { all };
        scoped
            .iter()
            .enumerate()
            .filter(move |(_, b)| b.context.is_some() && scope.allows(b.context))
            .chain(
                globals
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.context.is_none()),
            )
    }

    /// Resolve a single entry by registration index without inspecting
    /// the contexts or alternatives of preceding entries.
    #[must_use]
    pub fn binding(&self, index: usize) -> Option<BindingInfo<'_>> {
        let map = self.effective_ref();
        let binding = map.binds.get(index)?;
        Some(self.scope().describe(binding, map.leader))
    }

    /// All bindings in registration order, including out-of-scope and
    /// disabled entries. Like [`Self::effective_ref`], the first read after
    /// a profile change may rebuild the customized map. No key is consumed.
    pub fn bindings(&self) -> impl ExactSizeIterator<Item = BindingInfo<'_>> {
        let map = self.effective_ref();
        let scope = self.scope();
        map.binds.iter().map(move |b| scope.describe(b, map.leader))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Keymap;

    #[test]
    fn reported_contexts_match_dispatch_through_overrides_and_capture() {
        let map = Keymap::new("custom")
            .bound(Action::Help, &["f1"])
            .bound_in("sheet", Action::Custom("export"), &["g e", "ctrl+e"])
            .bound_in("editor", Action::Custom("save"), &["ctrl+s"]);
        let mut maps = Keymaps::from_maps(vec![map]);
        maps.register_context("editor", Capture::Text);
        maps.set_override(Action::Help, "none");
        for step in [None, Some("sheet"), Some("editor")] {
            if let Some(name) = step {
                maps.push_context(name);
            }
            let bindings = maps.bindings().collect::<Vec<_>>();
            assert_eq!(bindings.len(), 3);
            assert!(maps.binding(3).is_none());
            for (index, entry) in bindings.iter().enumerate() {
                let by_index = maps.binding(index).unwrap();
                assert_eq!(by_index.action, entry.action);
                assert_eq!(by_index.in_scope, entry.in_scope);
                assert_eq!(by_index.sequences, entry.sequences);
            }
            assert_eq!(bindings[0].to_string(), "—");
            assert_eq!(bindings[0].in_scope, step != Some("editor"));
            assert_eq!(bindings[1].in_scope, step == Some("sheet"));
            assert_eq!(bindings[2].in_scope, step == Some("editor"));
            assert!(bindings[1].to_string().contains(" / "));
            for (b, item) in maps.effective_ref().binds.iter().zip(bindings) {
                assert_eq!(
                    maps.eligible().any(|active| std::ptr::eq(active, b)),
                    item.in_scope
                );
            }
        }
    }
}
