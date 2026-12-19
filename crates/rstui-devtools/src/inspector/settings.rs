use std::{fmt, str::FromStr};

/// How the row list and the selected row's fields share the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InspectorLayout {
    /// Prefer columns above 68 cells and stack on narrow screens.
    #[default]
    Auto,
    /// Display the list on the left and fields on the right.
    Columns,
    /// Display the list above the fields.
    Stacked,
}

/// Small, versioned preferences. Persist `settings.to_string()` with
/// the application's settings and restore with `parse()`. The stored
/// representation excludes filters, diagnostics, recording state and IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InspectorSettings {
    /// Initially selected panel, zero-based. Clamped to available panels.
    pub tab: usize,
    /// Preferred pane arrangement.
    pub layout: InspectorLayout,
    /// Percentage reserved for the list, clamped to 10 through 90.
    pub split: u16,
    /// Whether the details pane is visible when the terminal has space.
    pub details: bool,
}

impl Default for InspectorSettings {
    fn default() -> Self {
        Self {
            tab: 0,
            layout: InspectorLayout::Auto,
            split: 55,
            details: true,
        }
    }
}

/// The preferences have an unknown version or an invalid field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidSettings;
impl std::error::Error for InvalidSettings {}
impl fmt::Display for InvalidSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid inspector settings or unsupported version")
    }
}
impl fmt::Display for InspectorSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let layout = match self.layout {
            InspectorLayout::Auto => "auto",
            InspectorLayout::Columns => "columns",
            InspectorLayout::Stacked => "stacked",
        };
        write!(
            f,
            "v1 {layout} {} {} {}",
            self.split.clamp(10, 90),
            self.tab,
            self.details
        )
    }
}

impl FromStr for InspectorSettings {
    type Err = InvalidSettings;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split_ascii_whitespace();
        if parts.next() != Some("v1") {
            return Err(InvalidSettings);
        }
        let layout = match parts.next() {
            Some("auto") => InspectorLayout::Auto,
            Some("columns") => InspectorLayout::Columns,
            Some("stacked") => InspectorLayout::Stacked,
            _ => return Err(InvalidSettings),
        };
        let split = parts
            .next()
            .ok_or(InvalidSettings)?
            .parse()
            .map_err(|_| InvalidSettings)?;
        let tab = parts
            .next()
            .ok_or(InvalidSettings)?
            .parse()
            .map_err(|_| InvalidSettings)?;
        let details = parts
            .next()
            .ok_or(InvalidSettings)?
            .parse()
            .map_err(|_| InvalidSettings)?;
        if parts.next().is_some() || !(10..=90).contains(&split) {
            return Err(InvalidSettings);
        }
        Ok(Self {
            tab,
            layout,
            split,
            details,
        })
    }
}
