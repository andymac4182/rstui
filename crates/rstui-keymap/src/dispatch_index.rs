//! Lookup by an entire normalized prefix. Built as part of configuration
//! so focus changes, mismatch recovery and late keys allocate nothing.

use super::{Action, Bind, Capture, KeySequence, Keymap, Keymaps, Resolved};
use std::collections::HashMap;

// Linear dispatch is competitive for the short built-in maps. A binding
// counts at least once, even if disabled. Profile configuration may also
// put all alternatives in a single binding.
const LINEAR_LIMIT: usize = 32;
// A complete match at any registration position outranks a prefix.
const PREFIX: usize = usize::MAX;

#[derive(Clone, Debug, Default)]
struct Index {
    entries: HashMap<(Option<&'static str>, KeySequence), usize>,
    scoped: bool,
    duplicate: bool,
}

impl Index {
    fn insert(&mut self, position: usize, binding: &Bind) {
        self.scoped |= binding.context.is_some();
        for keys in binding.triggers.as_slice() {
            let mut prefix = KeySequence::default();
            for chord in keys.chords() {
                prefix.push(*chord);
                let entry = self
                    .entries
                    .entry((binding.context, prefix))
                    .or_insert(PREFIX);
                if prefix.chords().len() == keys.chords().len() {
                    if *entry == PREFIX {
                        *entry = position;
                    } else {
                        self.duplicate = true;
                    }
                }
            }
        }
    }

    fn lookup(&self, maps: &Keymaps, candidate: KeySequence) -> Option<usize> {
        let get = |context| self.entries.get(&(context, candidate)).copied();
        if let Some(top) = maps.context() {
            if maps.capture_of(top) == Capture::Text {
                return get(Some(top));
            }
            if self.scoped {
                // Dispatch tests scoped binds in registration order,
                // then globals. An incomplete scoped match still permits
                // an exact global match.
                match maps.ctx.iter().filter_map(|&c| get(Some(c))).min() {
                    Some(PREFIX) => return get(None).or(Some(PREFIX)),
                    Some(index) => return Some(index),
                    None => {}
                }
            }
        }
        get(None)
    }
}

#[derive(Clone, Debug)]
pub(super) struct Prepared {
    pub map: Keymap,
    // A clone can reuse the same labels until either branch is edited.
    // Never rely on the address of a profile or its display name.
    pub revision: rstui_core::RequestId,
    index: Option<Box<Index>>,
    count: usize,
}

fn weight(b: &Bind) -> usize {
    b.triggers.as_slice().len().max(1)
}

impl Prepared {
    pub fn new(map: Keymap) -> Self {
        let count = map.binds.iter().map(weight).sum();
        let mut out = Self {
            map,
            revision: rstui_core::RequestId::next(),
            index: None,
            count,
        };
        out.prepare();
        out
    }

    // Conflict reports span contexts. The index answers this directly
    // only when all shortcuts share the same global namespace.
    pub fn known_unique(&self) -> bool {
        self.index
            .as_ref()
            .is_some_and(|i| !i.scoped && !i.duplicate)
    }

    fn prepare(&mut self) {
        if self.count <= LINEAR_LIMIT {
            return;
        }
        let mut table = Index::default();
        for (i, b) in self.map.binds.iter().enumerate() {
            // Reserve for likely unique prefixes after a small sample.
            // Hundreds of disabled or duplicate bindings can share zero
            // or one entry. Don't reserve space for each of them.
            if i == LINEAR_LIMIT && table.entries.len() >= LINEAR_LIMIT {
                table
                    .entries
                    .reserve(self.count.saturating_sub(table.entries.len()));
            }
            table.insert(i, b);
        }
        self.index = Some(Box::new(table));
    }

    pub fn append(&mut self, context: Option<&'static str>, action: Action, keys: &str) {
        self.revision = rstui_core::RequestId::next();
        let i = self.map.binds.len();
        self.map.bind_ctx(context, action, keys.split(','));
        let binding = &self.map.binds[i];
        self.count += weight(binding);
        if let Some(index) = &mut self.index {
            index.insert(i, binding);
        } else if self.count > LINEAR_LIMIT {
            self.prepare();
        }
    }
}

impl Keymaps {
    pub(super) fn lookup(&self, candidate: &KeySequence) -> Resolved {
        let prepared = self.prepared();
        let Some(index) = &prepared.index else {
            if self.ctx.is_empty() {
                return Self::match_sequence(
                    prepared.map.binds.iter().filter(|b| b.context.is_none()),
                    candidate,
                );
            }
            return Self::match_sequence(self.eligible(), candidate);
        };
        match index.lookup(self, *candidate) {
            Some(PREFIX) => Resolved::Pending,
            Some(i) => Resolved::Act(prepared.map.binds[i].action),
            None => Resolved::Fall,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KeyCode, KeyEvent, KeyModifiers};

    const TARGET: Action = Action::Custom("target");

    fn padded(name: &'static str) -> Keymap {
        let mut map = Keymap::new(name);
        for i in 0..64 {
            let text = format!("g {} {}", i / 10, i % 10);
            map.bind(Action::Goto(i), &[&text]);
        }
        map
    }

    fn result(maps: &Keymaps, text: &str) -> Resolved {
        let candidate = KeySequence::parse(text, None).unwrap();
        let r = maps.lookup(&candidate);
        assert_eq!(
            r,
            Keymaps::match_sequence(maps.eligible(), &candidate),
            "{text}"
        );
        r
    }

    #[test]
    fn exact_scoped_and_global_actions_outrank_unfinished_sequences() {
        let map = padded("Demo")
            .bound(Action::Quit, &["q"])
            .bound_in("top", Action::Help, &["q u", "x u", "y"])
            .bound_in("first", TARGET, &["x", "y"])
            .bound_in("top", Action::Drawer, &["x"]);
        let mut maps = Keymaps::from_maps(vec![map]);
        assert_eq!(result(&maps, "q"), Resolved::Act(Action::Quit));
        assert_eq!(result(&maps, "x"), Resolved::Fall);
        maps.push_context("first");
        maps.push_context("top");
        assert_eq!(result(&maps, "q"), Resolved::Act(Action::Quit));
        assert_eq!(result(&maps, "x"), Resolved::Act(TARGET));
        // Registration order wins even if contexts were pushed in reverse.
        assert_eq!(result(&maps, "y"), Resolved::Act(Action::Help));
        maps.register_context("top", Capture::Text);
        assert_eq!(result(&maps, "q"), Resolved::Pending);
        assert_eq!(result(&maps, "q u"), Resolved::Act(Action::Help));
        assert_eq!(result(&maps, "x"), Resolved::Act(Action::Drawer));
        assert_eq!(result(&maps, "g 1 0"), Resolved::Fall);
    }

    #[test]
    fn late_additions_oversized_alternative_lists_and_overrides_are_indexed() {
        let mut maps = Keymaps::from_maps(vec![Keymap::new("A"), padded("B")]);
        for n in 0..36 {
            maps.bind(Action::Goto(n), &format!("x {} {}", n / 10, n % 10));
        }
        assert!(maps.prepared().index.is_some());
        assert_eq!(result(&maps, "x 3 5"), Resolved::Act(Action::Goto(35)));
        maps.bind_in("draft", TARGET, "x 3 5");
        maps.set_context("draft");
        assert_eq!(result(&maps, "x 3 5"), Resolved::Act(TARGET));
        assert!(maps.set_override_in("draft", TARGET, "ctrl+z, g h"));
        assert_eq!(result(&maps, "x 3 5"), Resolved::Act(Action::Goto(35)));
        assert_eq!(result(&maps, "g h"), Resolved::Act(TARGET));
        maps.cycle();
        assert_eq!(result(&maps, "ctrl+z"), Resolved::Act(TARGET));
        assert_eq!(result(&maps, "g 0 0"), Resolved::Act(Action::Goto(0)));
        maps.clear_overrides();
        assert_eq!(result(&maps, "x 3 5"), Resolved::Act(TARGET));
        assert_eq!(result(&maps, "g h"), Resolved::Fall);
        let keys: Vec<_> = (0..100)
            .map(|i| format!("x {} {}", i / 10, i % 10))
            .collect();
        let one = Keymap::new("Single")
            .bound(TARGET, &keys.iter().map(String::as_str).collect::<Vec<_>>());
        let maps = Keymaps::from_maps(vec![one]);
        assert!(maps.prepared().index.is_some());
        assert_eq!(result(&maps, "x 9"), Resolved::Pending);
        assert_eq!(result(&maps, "x 9 9"), Resolved::Act(TARGET));
    }

    #[test]
    fn generated_dispatch_trace_matches_scanning_across_edits_and_focus_changes() {
        let mut state = 0x7398_6241u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 8
        };
        let mut profiles = Vec::new();
        let letters = ['a', 'b', 'c', 'd', 'e', 'g', 'h', 'π'];
        let pick = |n: u32| letters[n as usize % letters.len()];
        for name in ["First", "Second"] {
            let mut map = padded(name);
            for _ in 0..300 {
                let n = next() % 8 + 1;
                let mut s = String::new();
                for _ in 0..n {
                    s.push(pick(next()));
                    s.push(' ');
                }
                let action = Action::Goto((next() % 29) as u8);
                match next() % 4 {
                    0 => map.bind_in("grid", action, &[&s]),
                    1 => map.bind_in("text", action, &[&s]),
                    2 => map.bind_in("layer", action, &[&s]),
                    _ => map.bind(action, &[&s]),
                }
            }
            map.bind(Action::Help, &["f1"]);
            profiles.push(map);
        }
        let mut fast = Keymaps::from_maps(profiles);
        fast.register_context("text", Capture::Text);
        let mut scan = fast.clone();
        let mut now = 0u64;
        for i in 0..12_000 {
            let op = next() % 150;
            let code = KeyCode::Char(pick(next()));
            let event = KeyEvent::new(
                code,
                if next() % 12 == 0 {
                    KeyModifiers::CONTROL
                } else {
                    KeyModifiers::NONE
                },
            );
            now += if next() % 20 == 0 { 1200 } else { 8 };
            for m in [&mut fast, &mut scan] {
                match op {
                    0 => m.set_context("grid"),
                    1 => m.push_context("text"),
                    2 => {
                        m.pop_context();
                    }
                    3 => m.set_context(None),
                    4 => {
                        m.cycle();
                    }
                    5 => m.set_override(Action::Help, "a, b c"),
                    6 => m.clear_overrides(),
                    7 => m.push_context("layer"),
                    _ => {}
                }
            }
            assert!(fast.prepared().index.is_some());
            let _ = scan.effective_ref();
            scan.sets[scan.active].index = None;
            if let Some(m) = scan.customized.get_mut() {
                m.index = None;
            }
            assert_eq!(
                fast.dispatch(&event, now),
                scan.dispatch(&event, now),
                "event {i}"
            );
            assert_eq!(fast.pending_keys(), scan.pending_keys(), "prefix {i}");
        }
    }
}
