//! Integer editing that separates a partial draft from the committed value.
use crate::Input;
use rstui_core::{Buffer, Color, Rect, Style, TextEdit, Widget};
use std::fmt;

/// Why a draft cannot be committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberError {
    /// Empty, not an integer or outside the representable signed range.
    Invalid,
    /// Outside the configured inclusive bounds.
    Outside {
        /// Minimum allowed value.
        min: i64,
        /// Maximum allowed value.
        max: i64,
    },
}
impl fmt::Display for NumberError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => f.write_str("enter a whole number"),
            Self::Outside { min, max } => write!(f, "enter a number between {min} and {max}"),
        }
    }
}
impl std::error::Error for NumberError {}

/// An integer editor with separate draft, validation and commit steps.
/// Partial input such as an empty string or minus sign remains editable.
#[derive(Debug)]
pub struct NumberField {
    edit: TextEdit,
    value: i64,
    min: i64,
    max: i64,
}
impl NumberField {
    /// Start at a value clamped to the given bounds.
    #[must_use]
    pub fn new(value: i64, min: i64, max: i64) -> Self {
        let (min, max) = (min.min(max), min.max(max));
        let value = value.clamp(min, max);
        Self {
            edit: TextEdit::from_value(value.to_string()),
            value,
            min,
            max,
        }
    }
    /// Last successfully committed value.
    #[must_use]
    pub fn value(&self) -> i64 {
        self.value
    }
    /// Current draft.
    #[must_use]
    pub fn draft(&self) -> &str {
        self.edit.value()
    }
    /// Use the ordinary text editing and paste APIs on the draft.
    pub fn edit(&mut self) -> &mut TextEdit {
        &mut self.edit
    }
    /// Validate without changing the saved number.
    pub fn parse(&self) -> Result<i64, NumberError> {
        let n = self
            .draft()
            .trim()
            .parse()
            .map_err(|_| NumberError::Invalid)?;
        if !(self.min..=self.max).contains(&n) {
            return Err(NumberError::Outside {
                min: self.min,
                max: self.max,
            });
        }
        Ok(n)
    }
    /// Apply a valid draft. Retain the draft for correction on failure.
    pub fn commit(&mut self) -> Result<i64, NumberError> {
        self.value = self.parse()?;
        self.revert();
        Ok(self.value)
    }
    /// Discard the draft and show the last committed number.
    pub fn revert(&mut self) {
        self.edit.clear();
        self.edit
            .insert_str(&rstui_core::format_inline!("{}", self.value));
    }
    /// Nudge a valid draft by a signed amount without committing. Values
    /// saturate at the configured bounds.
    pub fn step(&mut self, delta: i64) -> Result<i64, NumberError> {
        let n = self
            .parse()?
            .saturating_add(delta)
            .clamp(self.min, self.max);
        self.edit.clear();
        self.edit.insert_str(&rstui_core::format_inline!("{n}"));
        Ok(n)
    }
}

/// A single-line numeric input. The caller decides when to validate and
/// when to commit, for example on Enter or focus loss.
#[derive(Debug, Clone, Copy)]
pub struct NumberInput<'a> {
    field: &'a NumberField,
    focused: bool,
    invalid: Style,
}
impl<'a> NumberInput<'a> {
    /// Project the current draft.
    #[must_use]
    pub fn new(field: &'a NumberField) -> Self {
        Self {
            field,
            focused: false,
            invalid: Style::new().fg(Color::Red),
        }
    }
    /// Show the cursor.
    #[must_use]
    pub fn focused(mut self, yes: bool) -> Self {
        self.focused = yes;
        self
    }
    /// Override the invalid-draft style.
    #[must_use]
    pub fn invalid_style(mut self, style: Style) -> Self {
        self.invalid = style;
        self
    }
}
impl Widget for NumberInput<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let style = if self.field.parse().is_err() {
            self.invalid
        } else {
            Style::new()
        };
        Input::new(&self.field.edit)
            .focused(self.focused)
            .style(style)
            .render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_drafts_revert_and_overshoot_is_bounded() {
        let mut n = NumberField::new(2, -3, 15);
        n.edit().set_value("-");
        assert_eq!(n.commit(), Err(NumberError::Invalid));
        assert_eq!(n.value(), 2);
        n.edit().insert_str("2");
        assert_eq!(n.commit(), Ok(-2));
        assert_eq!(n.step(i64::MAX), Ok(15));
        n.revert();
        assert_eq!(n.draft(), "-2");
        n.edit().set_value(" 90");
        assert!(matches!(n.commit(), Err(NumberError::Outside { .. })));
    }
}
