//! Keep the common focus chain in the keymap itself. Opening the first
//! text field or a modal over it never needs a growing vector.
use std::ops::Deref;

const LOCAL: usize = 4;
type Name = &'static str;

#[derive(Clone, Debug)]
pub(super) enum Contexts {
    Inline([Name; LOCAL], usize),
    Extended(Vec<Name>),
}

impl Default for Contexts {
    fn default() -> Self {
        Self::Inline([""; LOCAL], 0)
    }
}

impl Deref for Contexts {
    type Target = [Name];

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Inline(slots, n) => &slots[..*n],
            Self::Extended(slots) => slots,
        }
    }
}

impl Contexts {
    pub fn clear(&mut self) {
        match self {
            Self::Inline(_, n) => *n = 0,
            Self::Extended(slots) => slots.clear(),
        }
    }

    pub fn push(&mut self, name: Name) {
        match self {
            Self::Inline(slots, n) if *n < LOCAL => {
                slots[*n] = name;
                *n += 1;
            }
            Self::Inline(slots, _) => {
                let mut more = Vec::with_capacity(LOCAL * 2);
                more.extend_from_slice(slots);
                more.push(name);
                *self = Self::Extended(more);
            }
            Self::Extended(slots) => slots.push(name),
        }
    }

    pub fn pop(&mut self) -> Option<Name> {
        match self {
            Self::Inline(slots, n) => {
                *n = n.checked_sub(1)?;
                Some(slots[*n])
            }
            Self::Extended(slots) => slots.pop(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_focus_keeps_order_and_reuses_capacity_after_spilling() {
        let mut stack = Contexts::default();
        let names = ["root", "grid", "popup", "field", "help", "link"];
        for (i, name) in names.into_iter().enumerate() {
            stack.push(name);
            assert_eq!(&*stack, &names[..=i]);
            assert_eq!(matches!(stack, Contexts::Inline(..)), i < LOCAL);
        }
        let copy = stack.clone();
        let base = stack.as_ptr();
        for name in names.into_iter().rev() {
            assert_eq!(stack.pop(), Some(name));
        }
        assert_eq!(stack.pop(), None);
        stack.push("shell");
        assert_eq!(&*stack, ["shell"]);
        stack.clear();
        assert!(stack.is_empty());
        assert_eq!(base, stack.as_ptr());
        assert_eq!(&*copy, names);
    }
}
