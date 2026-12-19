//! Reducer-side facet choices and searchable, scrollable counts.

use super::{CellValue, Facets, label};
use rstui_core::{Buffer, Color, InlineText, Modifier, Position, Rect, Style, Widget};
use std::collections::HashSet;

/// Selected display labels within one facet. Missing values are a separate
/// choice, distinct from both an empty string and a literal "(missing)".
#[derive(Debug, Default, Clone)]
pub struct FacetSelection {
    labels: HashSet<String>,
    missing: bool,
    spare: Vec<String>,
}
impl FacetSelection {
    /// Number of selected values, including the missing option.
    #[must_use]
    pub fn len(&self) -> usize {
        self.labels.len() + usize::from(self.missing)
    }
    /// True when the filter accepts all values.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.labels.is_empty() && !self.missing
    }
    /// Whether the given label or missing value is checked.
    #[must_use]
    pub fn contains(&self, label: Option<&str>) -> bool {
        label.map_or(self.missing, |s| self.labels.contains(s))
    }
    /// Toggle a value from [`FacetMenu::hit_test`]. Retain label storage
    /// for the next selection. Returns the new check state.
    pub fn toggle(&mut self, label: Option<&str>) -> bool {
        let Some(label) = label else {
            self.missing = !self.missing;
            return self.missing;
        };
        if let Some(mut old) = self.labels.take(label) {
            old.clear();
            self.spare.push(old);
            false
        } else {
            let mut value = self.spare.pop().unwrap_or_default();
            value.push_str(label);
            self.labels.insert(value)
        }
    }
    /// Clear all checks while retaining capacity.
    pub fn clear(&mut self) {
        for mut label in self.labels.drain() {
            label.clear();
            self.spare.push(label);
        }
        self.missing = false;
    }
    /// Include a cell if any checked option matches. No checks means no restriction.
    #[must_use]
    pub fn accepts(&self, value: CellValue<'_>) -> bool {
        self.is_empty()
            || if value == CellValue::Empty {
                self.missing
            } else {
                value.with_text(|s| self.labels.contains(s))
            }
    }
}

/// Distinct label and number of matching rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FacetValue<'a> {
    /// Empty cells use `None`.
    pub label: Option<&'a str>,
    /// Count computed without the column's own filters.
    pub count: usize,
}

/// Flatten counts once in the reducer, so scrolling near the end costs
/// the same as scrolling near the start.
#[derive(Debug, Default, Clone)]
pub struct FacetIndex<'a> {
    rows: Vec<FacetValue<'a>>,
}
impl<'a> FacetIndex<'a> {
    /// Index all labels alphabetically and place missing values last.
    #[must_use]
    pub fn new(facets: &'a Facets<'_>) -> Self {
        let mut result = Self::default();
        result.rebuild(facets, "", false);
        result
    }
    /// Filter labels with an ASCII case-insensitive substring and optionally
    /// order by descending frequency. Reuse storage from the previous query.
    pub fn rebuild(&mut self, facets: &'a Facets<'_>, search: &str, most_common: bool) {
        self.rows.clear();
        for (text, &count) in &facets.counts {
            if super::source::includes(text, search) {
                self.rows.push(FacetValue {
                    label: Some(text),
                    count,
                });
            }
        }
        if most_common {
            self.rows
                .sort_unstable_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
        }
        if facets.missing != 0 && super::source::includes("(missing)", search) {
            self.rows.push(FacetValue {
                label: None,
                count: facets.missing,
            });
        }
    }
    /// Matching options in menu order.
    #[must_use]
    pub fn rows(&self) -> &[FacetValue<'a>] {
        &self.rows
    }
}

/// Palette shared by filter chips and facet lists.
#[derive(Debug, Clone, Copy)]
pub struct FilterStyle {
    /// Normal option or field.
    pub normal: Style,
    /// Highlighted field or list row.
    pub focused: Style,
    /// Selected options and close targets.
    pub accent: Style,
}
impl Default for FilterStyle {
    fn default() -> Self {
        Self {
            normal: Style::new(),
            focused: Style::new().add_modifier(Modifier::REVERSED),
            accent: Style::new().fg(Color::Cyan),
        }
    }
}

/// A scrolling facet selector with right-aligned counts. Use the same
/// [`FacetSelection`] to construct [`Predicate::Facet`](super::Predicate::Facet).
#[derive(Clone, Copy)]
pub struct FacetMenu<'a> {
    rows: &'a [FacetValue<'a>],
    checked: &'a FacetSelection,
    offset: usize,
    focus: Option<usize>,
    style: FilterStyle,
}
impl<'a> FacetMenu<'a> {
    /// Borrow the current set of matching choices and checks.
    #[must_use]
    pub fn new(rows: &'a [FacetValue<'a>], checked: &'a FacetSelection) -> Self {
        Self {
            rows,
            checked,
            offset: 0,
            focus: None,
            style: FilterStyle::default(),
        }
    }
    /// Set the first visible option and the focused index in display order.
    #[must_use]
    pub fn window(mut self, top: usize, focus: Option<usize>) -> Self {
        self.offset = top;
        self.focus = focus;
        self
    }
    /// Set the menu palette.
    #[must_use]
    pub fn style(mut self, style: FilterStyle) -> Self {
        self.style = style;
        self
    }
    fn top(&self, area: Rect) -> usize {
        self.offset
            .min(self.rows.len().saturating_sub(area.height.into()))
    }
    /// Retrieve a choice including its optional label and count.
    #[must_use]
    pub fn hit_test(&self, area: Rect, pos: Position) -> Option<FacetValue<'a>> {
        if !area.contains(pos) {
            return None;
        }
        self.rows
            .get(self.top(area) + usize::from(pos.y - area.y))
            .copied()
    }
}
impl Widget for FacetMenu<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let top = self.top(area);
        for y in clip.y..clip.bottom() {
            let i = top + usize::from(y - area.y);
            let Some(item) = self.rows.get(i) else {
                break;
            };
            let selected = self.checked.contains(item.label);
            let mut style = if selected {
                self.style.accent
            } else {
                self.style.normal
            };
            if self.focus == Some(i) {
                style = style.patch(self.style.focused);
            }
            let line = Rect::new(clip.x, y, clip.width, 1);
            buf.set_style(line, style);
            let write = |buf: &mut Buffer, x: u16, width: u16, s: &str| {
                let rect = Rect::new(x, y, width, 1).intersection(clip);
                if !rect.is_empty() {
                    label(buf, rect, s, (rect.x - x) as usize, Style::new());
                }
            };
            write(
                buf,
                area.x,
                area.width.min(3),
                if selected { "[x]" } else { "[ ]" },
            );
            if area.width <= 4 {
                continue;
            }
            let count = InlineText::<24>::new(format_args!("{}", item.count));
            let width = count.as_str().len() as u16;
            let mut remaining = area.width - 4;
            if remaining > width + 1 {
                remaining -= width + 1;
                write(buf, area.right() - width, width, count.as_str());
            }
            write(
                buf,
                area.x + 4,
                remaining,
                item.label.unwrap_or("(missing)"),
            );
        }
    }
}
