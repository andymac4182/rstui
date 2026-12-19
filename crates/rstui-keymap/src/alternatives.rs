//! Most actions have one shortcut. Keep it next to the action and
//! borrow it as a slice just like a list of alternatives.
use super::{KeySequence, Keymap};
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub(super) enum Alternatives {
    Disabled,
    One(KeySequence),
    Many(Vec<KeySequence>),
}

impl Alternatives {
    pub fn as_slice(&self) -> &[KeySequence] {
        match self {
            Self::Disabled => &[],
            Self::One(seq) => std::slice::from_ref(seq),
            Self::Many(choices) => choices,
        }
    }
}

impl Keymap {
    pub(super) fn alternatives<'a>(&self, specs: impl Iterator<Item = &'a str>) -> Alternatives {
        let mut choices = specs.filter_map(|text| {
            let seq = KeySequence::parse(text, self.leader)?;
            self.keeps(&seq).then_some(seq)
        });
        let Some(first) = choices.next() else {
            return Alternatives::Disabled;
        };
        // An OS-specific spelling may equal the portable binding.
        let Some(second) = choices.find(|s| *s != first) else {
            return Alternatives::One(first);
        };
        let upper = choices.size_hint().1.unwrap_or(0);
        let mut out = Vec::with_capacity(2 + upper.min(16));
        out.extend([first, second]);
        for seq in choices {
            if out.len() >= 16 || !out.contains(&seq) {
                out.push(seq);
            }
        }
        if out.len() > 16 {
            // Keep order, borrowing the parsed sequences during deduplication.
            // No second copy of a potentially long shortcut list.
            let keep = {
                let mut seen = HashSet::with_capacity(out.len());
                out.iter().map(|seq| seen.insert(seq)).collect::<Vec<_>>()
            };
            let mut unique = keep.into_iter();
            out.retain(|_| unique.next().expect("one flag per sequence"));
        }
        Alternatives::Many(out)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Action, KeySequence, Keymap, Keymaps};

    #[test]
    fn long_lists_preserve_first_spelling_order_and_compact_repeats() {
        let list: Vec<_> = (0..200)
            .map(|i| format!("g {} {} {}", i / 100, i / 10 % 10, i % 10))
            .collect();
        let mut specs = vec!["", "ctrl+c", "CTRL+C", "t"];
        specs.extend(list.iter().map(String::as_str));
        specs.extend(list.iter().rev().map(String::as_str));
        specs.extend(["T", "CTRL+C", "π"]);
        let mut maps = Keymaps::from_maps(vec![Keymap::new("Demo").bound(Action::Quit, &specs)]);
        let info = maps.binding(0).unwrap();
        assert_eq!(info.sequences.len(), 203);
        for (n, spec) in ["ctrl+c", "t"]
            .into_iter()
            .chain(list.iter().map(String::as_str))
            .chain(["π"])
            .enumerate()
        {
            assert_eq!(info.sequences[n], KeySequence::parse(spec, None).unwrap());
        }
        maps.set_override(Action::Quit, "none");
        assert!(maps.binding(0).unwrap().sequences.is_empty());
        maps.set_override(Action::Quit, "π,π");
        assert_eq!(maps.binding(0).unwrap().sequences.len(), 1);
        maps.set_override(Action::Quit, "π, t, π");
        assert_eq!(maps.binding(0).unwrap().sequences.len(), 2);
        maps.clear_overrides();
        assert_eq!(maps.binding(0).unwrap().sequences.len(), 203);
    }

    #[test]
    fn report_order_matches_first_registration_for_indexed_and_small_maps() {
        for count in [0, 100] {
            let mut map = Keymap::new("Demo").bound(Action::Quit, &["x", "z", "y"]);
            for n in 0..count {
                map.bind(Action::Goto(n), &[&format!("g {} {}", n / 10, n % 10)]);
            }
            let mut maps = Keymaps::from_maps(vec![map]);
            assert!(maps.conflicts().is_empty());
            maps.bind(Action::Help, "y, z, x");
            maps.bind(Action::Help, "y");
            maps.bind(Action::Drawer, "x");
            assert_eq!(
                maps.conflicts(),
                vec![
                    (
                        "X".to_owned(),
                        vec![Action::Quit, Action::Help, Action::Drawer]
                    ),
                    ("Z".to_owned(), vec![Action::Quit, Action::Help]),
                    ("Y".to_owned(), vec![Action::Quit, Action::Help])
                ]
            );
            maps.set_override(Action::Help, "none");
            assert_eq!(
                maps.conflicts(),
                vec![("X".to_owned(), vec![Action::Quit, Action::Drawer])]
            );
            maps.set_override(Action::Drawer, "none");
            assert!(maps.conflicts().is_empty());
            maps.bind_in("edit", Action::Palette, "x");
            assert_eq!(
                maps.conflicts(),
                vec![("X".to_owned(), vec![Action::Quit, Action::Palette])]
            );
        }
    }
}
